#[test]
fn synchronous_byte_reads_do_not_accumulate_duplicate_cycle_candidates() {
    collect_cycles();
    let bytes = bytes_from_vec(vec![17u8]);
    for _ in 0..100_000 {
        let argument = bytes.clone();
        assert_eq!(bytes_get(&argument, 0.0), 17.0);
    }
    CYCLE_CANDIDATES.with(|buffer| {
        assert!(buffer.borrow().len() <= 1, "one live backing must have at most one pending candidate");
    });
    // A surviving candidate can be recorded again after a collection pass.
    collect_cycles();
    drop(bytes.clone());
    CYCLE_CANDIDATES.with(|buffer| assert_eq!(buffer.borrow().len(), 1));
    drop(bytes);
    collect_cycles();
}

#[test]
fn synchronous_temporary_objects_do_not_retain_unbounded_dead_candidates() {
    collect_cycles();
    let baseline = live_heap_objects();
    for _ in 0..100_000 {
        let bytes = bytes_from_vec(vec![17u8]);
        drop(bytes.clone());
    }
    assert_eq!(live_heap_objects(), baseline);
    CYCLE_CANDIDATES.with(|buffer| {
        assert!(buffer.borrow().len() <= CYCLE_PRESSURE_THRESHOLD, "dead weak allocations must be pruned without tracing borrowed nodes");
    });
    collect_cycles();
}

#[test]
fn cycle_snapshot_traces_once_and_counts_parallel_edges_across_passes() {
    #[derive(Default)]
    struct Vertex {
        visits: Cell<usize>,
        edges: Vec<Gc<Vertex>>,
    }
    impl Trace for Vertex {
        fn trace(&self, tracer: &mut Tracer<'_>) {
            self.visits.set(self.visits.get() + 1);
            for child in &self.edges {
                tracer.edge(child);
            }
        }
    }
    impl ClearEdges for Vertex {
        fn clear_edges(&mut self) {
            self.edges.clear();
        }
    }

    collect_cycles();
    let baseline = live_heap_objects();
    let a = Gc::new(Vertex::default());
    let b = Gc::new(Vertex::default());
    a.with_mut(|n| n.edges.extend([b.clone(), b.clone()]));
    b.with_mut(|n| n.edges.push(a.clone()));
    let weak = b.downgrade();
    drop(b);
    assert_eq!(collect_cycles(), 0);
    a.with(|n| {
        assert_eq!(n.visits.get(), 1);
        n.edges[0].with(|target| assert_eq!(target.visits.get(), 1));
    });
    // The second traversal starts at the other endpoint. Do not mistake
    // an index cached on a node for another node in the next snapshot.
    drop(a);
    assert_eq!(collect_cycles(), 2);
    assert!(weak.upgrade().is_none());
    assert_eq!(live_heap_objects(), baseline);
}

#[test]
fn cycle_pressure_amortizes_live_scans_but_reacts_to_growth() {
    collect_cycles();
    let roots: Vec<_> = (0..512).map(|_| bytes_from_vec(vec![0])).collect();
    for root in &roots {
        drop(root.clone());
    }
    collect_cycles();
    let (budget, _) = CYCLE_BUDGET.with(Cell::get);
    assert!(budget > CYCLE_PRESSURE_THRESHOLD);
    for _ in 0..CYCLE_PRESSURE_THRESHOLD {
        drop(roots[0].clone());
    }
    collect_cycles_if_pressured();
    assert!(CYCLE_DROPS.with(Cell::get) >= CYCLE_PRESSURE_THRESHOLD);
    let growth: Vec<_> = (0..CYCLE_PRESSURE_THRESHOLD).map(|_| bytes_from_vec(vec![0])).collect();
    collect_cycles_if_pressured();
    assert_eq!(CYCLE_DROPS.with(Cell::get), 0);
    drop(growth);
    drop(roots);
    collect_cycles();
    assert_eq!(CYCLE_BUDGET.with(Cell::get).0, CYCLE_PRESSURE_THRESHOLD);
}
