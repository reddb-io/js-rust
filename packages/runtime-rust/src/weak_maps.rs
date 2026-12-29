// Conditional owning values indexed by non-owning map and key identities.
// Generated backends use one payload ABI for each nominal WeakMap owner.

#[derive(Clone)]
pub struct WeakKey {
    id: usize,
    node: DynNodeWeak,
}

impl WeakKey {
    pub fn new<T: Trace + ClearEdges + 'static>(value: &Gc<T>) -> Self {
        let node: DynNodeRc = value.rc().clone();
        Self {
            id: node.id(),
            node: Rc::downgrade(&node),
        }
    }
    /// Distinguishes objects that are alive at the same time.
    pub fn identity(&self) -> usize {
        self.id
    }
    fn alive(&self) -> bool {
        self.node.strong_count() != 0
    }
}

struct WeakEntry<V> {
    owner: WeakKey,
    key: WeakKey,
    value: V,
}
struct WeakEntries<V> {
    entries: RefCell<HashMap<(usize, usize), WeakEntry<V>>>,
}
struct Ephemeron {
    owner: WeakKey,
    key: WeakKey,
    edges: Vec<DynNodeWeak>,
}

trait EphemeronTable {
    fn snapshot(&self, output: &mut Vec<Ephemeron>);
    fn retain_live(&self, live: &dyn Fn(&WeakKey) -> bool);
}

impl<V: HeapValue> EphemeronTable for WeakEntries<V> {
    fn snapshot(&self, output: &mut Vec<Ephemeron>) {
        for entry in self.entries.borrow().values() {
            let mut edges = Vec::new();
            entry.value.trace_value(&mut Tracer {
                visit: &mut |edge| edges.push(edge),
            });
            output.push(Ephemeron {
                owner: entry.owner.clone(),
                key: entry.key.clone(),
                edges,
            });
        }
    }
    fn retain_live(&self, live: &dyn Fn(&WeakKey) -> bool) {
        self.entries
            .borrow_mut()
            .retain(|_, entry| live(&entry.owner) && live(&entry.key));
    }
}

struct WeakTableRegistration {
    table: Rc<dyn EphemeronTable>,
    payload: Rc<dyn Any>,
}
thread_local! {
    static WEAK_TABLES: RefCell<HashMap<std::any::TypeId, WeakTableRegistration>> = RefCell::new(HashMap::new());
}

fn weak_table<V: HeapValue>() -> Rc<WeakEntries<V>> {
    WEAK_TABLES.with(|tables| {
        let mut tables = tables.borrow_mut();
        let entry = tables
            .entry(std::any::TypeId::of::<V>())
            .or_insert_with(|| {
                let value = Rc::new(WeakEntries::<V> {
                    entries: RefCell::new(HashMap::new()),
                });
                WeakTableRegistration {
                    table: value.clone(),
                    payload: value,
                }
            });
        entry
            .payload
            .clone()
            .downcast::<WeakEntries<V>>()
            .expect("js-rust: weak payload ABI")
    })
}

fn weak_map_snapshot() -> Vec<Ephemeron> {
    let mut result = Vec::new();
    WEAK_TABLES.with(|tables| {
        for table in tables.borrow().values() {
            table.table.snapshot(&mut result);
        }
    });
    result
}

fn weak_map_retain_live(live: &dyn Fn(&WeakKey) -> bool) {
    WEAK_TABLES.with(|tables| {
        for table in tables.borrow().values() {
            table.table.retain_live(live);
        }
    });
}

pub fn weak_map_set<V: HeapValue>(owner: &WeakKey, key: &WeakKey, value: V) {
    if !owner.alive() || !key.alive() {
        return;
    }
    if let Some(node) = key.node.upgrade() {
        node.mark_weak_key();
    }
    let table = weak_table::<V>();
    let mut entries = table.entries.borrow_mut();
    // Prune on growth as well as at GC safe points. Sweeping on every
    // property read made accessing N objects with descriptors quadratic.
    if entries.len() == entries.capacity() {
        entries.retain(|_, entry| entry.owner.alive() && entry.key.alive());
    }
    entries.insert(
        (owner.id, key.id),
        WeakEntry {
            owner: owner.clone(),
            key: key.clone(),
            value,
        },
    );
}

/// Project only the requested metadata while borrowing the table. The
/// projection must not run user code or mutate this table. Callers release
/// this borrow before invoking accessors.
pub fn weak_map_project<V: HeapValue, R>(
    owner: &WeakKey,
    key: &WeakKey,
    project: impl FnOnce(&V) -> R,
) -> Option<R> {
    if !owner.alive() || !key.alive() {
        return None;
    }
    weak_table::<V>()
        .entries
        .borrow()
        .get(&(owner.id, key.id))
        .map(|entry| project(&entry.value))
}

pub fn weak_map_get<V: HeapValue>(owner: &WeakKey, key: &WeakKey) -> Option<V> {
    weak_map_project::<V, _>(owner, key, Clone::clone)
}

pub fn weak_map_has<V: HeapValue>(owner: &WeakKey, key: &WeakKey) -> bool {
    owner.alive()
        && key.alive()
        && weak_table::<V>().entries.borrow().contains_key(&(owner.id, key.id))
}

pub fn weak_map_delete<V: HeapValue>(owner: &WeakKey, key: &WeakKey) -> bool {
    let removed = weak_table::<V>().entries.borrow_mut().remove(&(owner.id, key.id));
    removed.is_some() && owner.alive() && key.alive()
}

#[cfg(test)]
#[path = "weak_maps.test.rs"]
mod weak_maps_tests;
