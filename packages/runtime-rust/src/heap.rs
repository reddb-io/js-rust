impl Tracer<'_> {
    pub fn edge<T>(&mut self, edge: &Gc<T>)
    where
        T: Trace + ClearEdges + 'static,
    {
        let node: DynNodeRc = edge.rc().clone();
        (self.visit)(Rc::downgrade(&node));
    }
}

/// Enumerates every owning heap edge in a payload.
pub trait Trace {
    fn trace(&self, tracer: &mut Tracer<'_>);
}

/// Removes every owning heap edge from a payload.
///
/// Collection calls this only for a set proven unreachable. Implementations
/// must leave scalar data valid, but may empty containers and `take()` object
/// fields. This explicit operation is what lets safe Rust break `Rc` cycles.
pub trait ClearEdges {
    fn clear_edges(&mut self);
}

struct Node<T> {
    id: usize,
    candidate: Cell<bool>,
    weak_key: Cell<bool>,
    collection_slot: Cell<usize>,
    value: RefCell<T>,
}

impl<T> DynNode for Node<T>
where
    T: Trace + ClearEdges + 'static,
{
    fn id(&self) -> usize {
        self.id
    }

    fn mark_weak_key(&self) {
        self.weak_key.set(true);
    }

    fn collection_slot(&self) -> &Cell<usize> {
        &self.collection_slot
    }

    fn clear_candidate(&self) {
        self.candidate.set(false);
    }

    fn trace(&self, tracer: &mut Tracer<'_>) {
        self.value.borrow().trace(tracer);
    }

    fn clear_edges(&self) {
        self.value.borrow_mut().clear_edges();
    }
}

impl<T> Drop for Node<T> {
    fn drop(&mut self) {
        // Native process exit runs TLS destructors in an unspecified order.
        // A program-owned TLS may release its final Gc after the runtime's
        // counters have already gone away; there is nothing left to audit in
        // that phase, so teardown must not turn a requested exit into a panic.
        let _ = LIVE_NODES.try_with(|count| count.set(count.get() - 1));
    }
}

/// Owned, address-stable handle for JavaScript heap objects.
///
/// `Gc<T>` deliberately exposes closure-based borrows instead of Rust
/// references whose lifetime could escape a runtime operation. Cloning a
/// handle preserves JavaScript identity. Dropping a handle records a weak
/// cycle candidate; `collect_cycles` performs safe trial deletion later.
pub struct Gc<T>
where
    T: Trace + ClearEdges + 'static,
{
    // `ManuallyDrop` keeps the payload type out of the drop check of rustc.
    // Most types of a program reach each other through these handles, and
    // rustc would walk that whole graph for each type a function drops. The
    // `Drop` implementation below takes the reference out.
    inner: ManuallyDrop<Option<Rc<Node<T>>>>,
}

impl<T> Gc<T>
where
    T: Trace + ClearEdges + 'static,
{
    pub fn new(value: T) -> Self {
        let id = NEXT_NODE_ID.with(|next| {
            let id = next.get();
            next.set(id.checked_add(1).expect("js-rust: heap id overflow"));
            id
        });
        LIVE_NODES.with(|count| count.set(count.get() + 1));
        Self {
            inner: ManuallyDrop::new(Some(Rc::new(Node {
                id,
                candidate: Cell::new(false),
                weak_key: Cell::new(false),
                collection_slot: Cell::new(usize::MAX),
                value: RefCell::new(value),
            }))),
        }
    }

    pub fn with<R>(&self, read: impl FnOnce(&T) -> R) -> R {
        read(&self.rc().value.borrow())
    }

    pub fn with_mut<R>(&self, write: impl FnOnce(&mut T) -> R) -> R {
        write(&mut self.rc().value.borrow_mut())
    }

    pub fn ptr_eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(self.rc(), other.rc())
    }

    /// A negative result rules out all WeakMap metadata without creating
    /// a weak handle. Deleting an entry keeps this conservative hint set.
    pub fn was_weak_key(&self) -> bool {
        self.rc().weak_key.get()
    }

    pub fn identity(&self) -> usize {
        self.rc().id
    }

    /// Creates a non-owning handle suitable for callbacks stored by this object.
    pub fn downgrade(&self) -> GcWeak<T> {
        GcWeak {
            inner: Rc::downgrade(self.rc()),
        }
    }

    fn rc(&self) -> &Rc<Node<T>> {
        self.inner.as_ref().expect("js-rust: moved heap handle")
    }
}

/// Non-owning counterpart to [`Gc`], used to avoid runtime-created cycles.
pub struct GcWeak<T>
where
    T: Trace + ClearEdges + 'static,
{
    inner: Weak<Node<T>>,
}

impl<T> GcWeak<T>
where
    T: Trace + ClearEdges + 'static,
{
    pub fn upgrade(&self) -> Option<Gc<T>> {
        self.inner.upgrade().map(|inner| Gc { inner: ManuallyDrop::new(Some(inner)) })
    }
}

impl<T> Clone for GcWeak<T>
where
    T: Trace + ClearEdges + 'static,
{
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<T> Clone for Gc<T>
where
    T: Trace + ClearEdges + 'static,
{
    fn clone(&self) -> Self {
        Self {
            inner: ManuallyDrop::new(Some(self.rc().clone())),
        }
    }
}

impl<T> Drop for Gc<T>
where
    T: Trace + ClearEdges + 'static,
{
    fn drop(&mut self) {
        let Some(node) = self.inner.take() else {
            return;
        };
        if Rc::strong_count(&node) == 1 {
            if Rc::weak_count(&node) != 0 {
                let _ = CYCLE_DROPS.try_with(|count| count.set(count.get().saturating_add(1)));
            }
            return;
        }
        let _ = CYCLE_DROPS.try_with(|count| count.set(count.get().saturating_add(1)));
        if node.candidate.replace(true) {
            return;
        }
        let erased: DynNodeRc = node;
        let candidate = Rc::downgrade(&erased);
        let _ = CYCLE_CANDIDATES.try_with(|buffer| {
            let mut buffer = buffer.borrow_mut();
            buffer.push(candidate);
            // Weak-count pruning never traces or borrows payloads, so it is
            // safe even while a container operation holds a mutable borrow.
            let _ = CYCLE_PRUNE_AT.try_with(|next| {
                if buffer.len() >= next.get() {
                    buffer.retain(|weak| weak.strong_count() > 0);
                    next.set(buffer.len().saturating_mul(2).max(CYCLE_PRESSURE_THRESHOLD));
                }
            });
        });
    }
}

/// Dropped-alias candidates that trigger an incremental collection pass.
///
/// Tracing borrows every candidate node, so collection is only safe between
/// callbacks; the event loop applies this threshold at its dispatch safe
/// point rather than inside `Gc::drop`, where a traced node may still be
/// mutably borrowed.
const CYCLE_PRESSURE_THRESHOLD: usize = 4096;

/// Run a collection pass when enough drop candidates have accumulated.
///
/// Count aliased drops separately from the deduplicated candidate queue:
/// repeated access to one object still schedules collection at the next
/// safe point, without retaining one Weak allocation per operation.
pub fn collect_cycles_if_pressured() -> usize {
    let drops = CYCLE_DROPS.with(Cell::get);
    if drops < CYCLE_PRESSURE_THRESHOLD {
        return 0;
    }
    let (budget, previous_live) = CYCLE_BUDGET.with(Cell::get);
    if drops >= budget || live_heap_objects().saturating_sub(previous_live) >= CYCLE_PRESSURE_THRESHOLD {
        collect_cycles()
    } else {
        0
    }
}

/// Collect cycles reachable from handles whose reference count decreased.
///
/// The pass snapshots the candidate subgraph, subtracts its internal edges
/// from each node's strong count, marks nodes with outside owners as live,
/// then clears edges only in the unmarked remainder. Working references are
/// explicitly discounted, so the collector itself never keeps garbage live.
pub fn collect_cycles() -> usize {
    let trace_start = std::env::var_os("JS_RUST_TRACE_GC").map(|_| std::time::Instant::now());
    let candidates = CYCLE_CANDIDATES.with(|buffer| std::mem::take(&mut *buffer.borrow_mut()));
    CYCLE_DROPS.with(|count| count.set(0));
    CYCLE_PRUNE_AT.with(|next| next.set(CYCLE_PRESSURE_THRESHOLD));
    // Keep exactly one strong handle per node. The slot stored on the node
    // is only a hint, validated against this pass even after an early exit.
    let mut nodes = Vec::<DynNodeRc>::with_capacity(candidates.len());
    let mut incoming = Vec::<usize>::with_capacity(candidates.len());
    let mut edges = Vec::new();
    let mut offsets = vec![0usize];

    fn register(node: DynNodeRc, nodes: &mut Vec<DynNodeRc>, incoming: &mut Vec<usize>) -> usize {
        let slot = node.collection_slot();
        if nodes.get(slot.get()).is_some_and(|existing| existing.id() == node.id()) {
            return slot.get();
        }
        let index = nodes.len();
        slot.set(index);
        node.clear_candidate();
        nodes.push(node);
        incoming.push(0);
        index
    }

    for candidate in candidates {
        if let Some(node) = candidate.upgrade() {
            register(node, &mut nodes, &mut incoming);
        }
    }

    // A weak value owns its edges physically, but they are live only when
    // both its owner and key are live. Account for dead owners as well.
    let ephemerons = weak_map_snapshot();
    let mut conditional = Vec::with_capacity(ephemerons.len());
    for entry in &ephemerons {
        let owner = entry.owner.node.upgrade().map(|n| register(n, &mut nodes, &mut incoming));
        let key = entry.key.node.upgrade().map(|n| register(n, &mut nodes, &mut incoming));
        let start = edges.len();
        for child in entry.edges.iter().filter_map(Weak::upgrade) {
            let index = register(child, &mut nodes, &mut incoming);
            incoming[index] += 1;
            edges.push(index);
        }
        if let (Some(owner), Some(key)) = (owner, key)
            && start < edges.len()
        {
            conditional.push((owner, key, start..edges.len()));
        }
    }

    // Traverse each payload once. Store the indices in one flat edge list
    // for both trial deletion and marking. Repeated edges count separately.
    offsets[0] = edges.len();
    let mut cursor = 0;
    while cursor < nodes.len() {
        nodes[cursor].clone().trace(&mut Tracer {
            visit: &mut |child| {
                if let Some(child) = child.upgrade() {
                    let index = register(child, &mut nodes, &mut incoming);
                    incoming[index] += 1;
                    edges.push(index);
                }
            },
        });
        offsets.push(edges.len());
        cursor += 1;
    }

    let mut live = vec![false; nodes.len()];
    let mut queue = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        if Rc::strong_count(node) > 1 + incoming[index] {
            live[index] = true;
            queue.push(index);
        }
    }

    loop {
        while let Some(index) = queue.pop() {
            for &child in &edges[offsets[index]..offsets[index + 1]] {
                if !live[child] {
                    live[child] = true;
                    queue.push(child);
                }
            }
        }
        conditional.retain(|(owner, key, range)| {
            if !live[*owner] || !live[*key] {
                return true;
            }
            for &child in &edges[range.clone()] {
                if !live[child] {
                    live[child] = true;
                    queue.push(child);
                }
            }
            false
        });
        if queue.is_empty() {
            break;
        }
    }

    // Keep every node pinned until all unreachable edges have been cleared.
    weak_map_retain_live(&|key| {
        key.node.upgrade().is_some_and(|node| {
            let index = node.collection_slot().get();
            nodes.get(index).is_some_and(|n| n.id() == key.id && live[index])
        })
    });
    let mut collected = 0;
    for (index, node) in nodes.iter().enumerate() {
        if !live[index] {
            node.clear_edges();
            collected += 1;
        }
    }
    let traced = nodes.len();
    drop(nodes);
    // Avoid retracing a large stable graph at every promise callback.
    // Only charge survivors of this scan. Heap growth still triggers the
    // original threshold, and even a stable graph gets a bounded rescan.
    let survivors = traced - collected;
    let budget = survivors.saturating_mul(16).clamp(CYCLE_PRESSURE_THRESHOLD, 65_536);
    CYCLE_BUDGET.with(|limit| limit.set((budget, live_heap_objects())));
    if let Some(start) = trace_start {
        eprintln!("js-rust: gc nodes={traced} freed={collected} weak={} us={}", ephemerons.len(), start.elapsed().as_micros());
    }
    collected
}
