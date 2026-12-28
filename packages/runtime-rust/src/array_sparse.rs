/// Values past the dense prefix, reachable in index order.
///
/// The tree maps an index to a position in `values` instead of owning the
/// value. The standard library's B-tree is thousands of functions per value
/// type, and a program can have hundreds of array types; this way it is
/// compiled once. Methods stay small for the same reason.
struct SparseTail<T> {
    positions: std::collections::BTreeMap<usize, usize>,
    values: Vec<(usize, T)>,
}

impl<T> SparseTail<T> {
    fn new() -> Self {
        Self {
            positions: std::collections::BTreeMap::new(),
            values: Vec::new(),
        }
    }

    fn contains(&self, index: usize) -> bool {
        self.positions.contains_key(&index)
    }

    fn get(&self, index: usize) -> Option<&T> {
        let position = *self.positions.get(&index)?;
        Some(&self.values[position].1)
    }

    fn insert(&mut self, index: usize, value: T) {
        if let Some(position) = self.positions.get(&index) {
            self.values[*position].1 = value;
        } else {
            self.positions.insert(index, self.values.len());
            self.values.push((index, value));
        }
    }

    fn remove(&mut self, index: usize) -> Option<T> {
        let position = self.positions.remove(&index)?;
        let (_, value) = self.values.swap_remove(position);
        if let Some((moved, _)) = self.values.get(position) {
            self.positions.insert(*moved, position);
        }
        Some(value)
    }

    fn truncate(&mut self, length: usize) {
        while let Some(index) = last_position(&self.positions) {
            if index < length {
                break;
            }
            self.remove(index);
        }
    }

    /// Drop index zero and move every other value down by one.
    fn shift(&mut self) {
        self.remove(0);
        shift_positions(&mut self.positions);
        for (index, _) in &mut self.values {
            *index -= 1;
        }
    }

    /// The first value at `start` or later.
    fn next(&self, start: usize) -> Option<(usize, &T)> {
        let (index, position) = next_position(&self.positions, start)?;
        Some((index, &self.values[position].1))
    }

    /// The last value at `limit` or earlier.
    fn previous(&self, limit: usize) -> Option<(usize, &T)> {
        let (index, position) = previous_position(&self.positions, limit)?;
        Some((index, &self.values[position].1))
    }
}

type SparsePositions = std::collections::BTreeMap<usize, usize>;
type SparseIndices = std::collections::BTreeSet<usize>;

fn last_position(positions: &SparsePositions) -> Option<usize> {
    positions.keys().next_back().copied()
}

fn next_position(positions: &SparsePositions, start: usize) -> Option<(usize, usize)> {
    let (index, position) = positions.range(start..).next()?;
    Some((*index, *position))
}

fn previous_position(positions: &SparsePositions, limit: usize) -> Option<(usize, usize)> {
    let (index, position) = positions.range(..=limit).next_back()?;
    Some((*index, *position))
}

fn shift_positions(positions: &mut SparsePositions) {
    *positions = std::mem::take(positions)
        .into_iter()
        .map(|(index, position)| (index - 1, position))
        .collect();
}

fn shift_indices(indices: &mut SparseIndices) {
    *indices = std::mem::take(indices)
        .into_iter()
        .filter_map(|index| index.checked_sub(1))
        .collect();
}

fn slice_indices(indices: &SparseIndices, start: usize, end: usize) -> SparseIndices {
    indices.range(start..end).map(|index| index - start).collect()
}

fn next_index(indices: &SparseIndices, start: usize) -> Option<usize> {
    indices.range(start..).next().copied()
}

fn previous_index(indices: &SparseIndices, limit: usize) -> Option<usize> {
    indices.range(..=limit).next_back().copied()
}

impl<T: ArrayElement> ArrayData<T> {
    fn stored_value(&self, index: usize) -> Option<&T> {
        self.elements
            .get(index)
            .or_else(|| self.sparse.as_ref()?.tail_values.get(index))
    }
}

/// Read a typed payload. Consumers that observe absence consult slot state first.
#[track_caller]
pub fn array_get<T: ArrayElement>(array: &JsArray<T>, index: f64) -> T {
    // Numeric non-index keys are ordinary properties, including negatives.
    if (!(0.0..f64::from(u32::MAX)).contains(&index) || index.fract() != 0.0)
        && let Some(value) = array_property_get(array, &number_to_string(index))
    {
        return value;
    }
    let index = array_index(index, false, array_len(array) as usize);
    array.with(|data| match &data.view {
        Some(view) => view.get(index as f64),
        None => {
            if data.slot_state(index) != ARRAY_VALUE {
                throw_type_error_code(format!("reading the missing array element {index} as a non-optional value is not supported yet"), "JSR3001");
            }
            data.stored_value(index).expect("js-rust: present array payload").clone()
        }
    })
}

pub fn array_next_present<T: ArrayElement>(array: &JsArray<T>, start: f64) -> f64 {
    if let Some(view) = array_view(array) {
        return view.next_present(start);
    }
    let len = array_len(array);
    if start.is_nan() || start >= len {
        return len;
    }
    let first = if start > 0.0 { start.ceil() } else { 0.0 };
    array.with(|data| {
        let Some(sparse) = data.sparse.as_ref().filter(|_| data.view.is_none()) else {
            return first;
        };
        let mut index = first as usize;
        while index < sparse.states.len() && data.slot_state(index) == ARRAY_HOLE {
            index += 1;
        }
        if index < sparse.states.len() {
            return index as f64;
        }
        let undefined = next_index(&sparse.tail_undefined, index);
        let value = next_position(&sparse.tail_values.positions, index);
        match (undefined, value) {
            (Some(undefined), Some((value, _))) => undefined.min(value) as f64,
            (Some(index), None) | (None, Some((index, _))) => index as f64,
            (None, None) => len,
        }
    })
}

pub fn array_previous_present<T: ArrayElement>(array: &JsArray<T>, start: f64) -> f64 {
    let len = array_len(array);
    if start.is_nan() || len == 0.0 || start < 0.0 {
        return -1.0;
    }
    let last = start.floor().min(len - 1.0);
    if array_view(array).is_some() {
        let mut index = last;
        while index >= 0.0 {
            if array_state(array, index) != ARRAY_HOLE as f64 {
                return index;
            }
            index -= 1.0;
        }
        return -1.0;
    }
    array.with(|data| {
        let Some(sparse) = data.sparse.as_ref() else {
            return last;
        };
        let limit = last as usize;
        let prefix = (0..=limit.min(sparse.states.len().saturating_sub(1)))
            .rev()
            .find(|index| data.slot_state(*index) != ARRAY_HOLE);
        let undefined = previous_index(&sparse.tail_undefined, limit);
        let value = previous_position(&sparse.tail_values.positions, limit).map(|(index, _)| index);
        // `None` orders before every index.
        match prefix.max(undefined).max(value) {
            Some(index) => index as f64,
            None => -1.0,
        }
    })
}

pub fn array_set<T: ArrayElement>(array: &JsArray<T>, index: f64, value: T) {
    array_require_template_writable(array);
    if !(0.0..f64::from(u32::MAX)).contains(&index) || index.fract() != 0.0 {
        array_property_set(array, number_to_string(index), value);
        return;
    }
    if let Some(view) = array_view(array) {
        view.set(index, value);
        return;
    }
    let at = array_canonical_index(index);
    array.with_mut(|data| {
        let stored = data.elements.len();
        if data.sparse.is_none() && at <= stored {
            if at == stored {
                data.elements.push(value)
            } else {
                data.elements[at] = value
            }
            return;
        }
        if at < stored {
            data.elements[at] = value;
            if let Some(sparse) = data.sparse.as_mut() {
                sparse.states[at] = ARRAY_VALUE;
            }
        } else {
            let length = data.logical_len();
            data.sparse_mut();
            let sparse = data
                .sparse
                .as_mut()
                .expect("js-rust: sparse array bookkeeping");
            if at - stored > ARRAY_DENSE_LIMIT {
                sparse.tail_undefined.remove(&at);
                sparse.tail_values.insert(at, value);
                sparse.length = length.max(at + 1);
                return;
            }
            for gap in stored..at {
                if let Some(existing) = sparse.tail_values.remove(gap) {
                    data.elements.push(existing);
                    sparse.states.push(ARRAY_VALUE);
                } else {
                    data.elements.push(value.clone());
                    sparse.states.push(if sparse.tail_undefined.remove(&gap) {
                        ARRAY_UNDEFINED
                    } else {
                        ARRAY_HOLE
                    });
                }
            }
            data.elements.push(value);
            sparse.tail_undefined.remove(&at);
            sparse.tail_values.remove(at);
            sparse.states.push(ARRAY_VALUE);
            sparse.length = length.max(at + 1);
        }
        data.normalize_sparse();
    });
}

pub fn array_slice<T: ArrayElement>(array: &JsArray<T>, start: f64, end: f64) -> JsArray<T> {
    if let Some(view) = array_view(array) {
        // Slice the owning storage before applying the typed projection.
        // Otherwise a valid JavaScript value hidden by a narrowed view (such
        // as undefined after a non-null assertion) is eagerly converted.
        return view.slice(start, end);
    }
    array.with(|data| {
        let Some(sparse) = data.sparse.as_ref().filter(|_| data.view.is_none()) else {
            let elements = data.elements();
            let start = array_relative_index(start, elements.len());
            let end = array_relative_index(end, elements.len()).max(start);
            return array_new(elements[start..end].to_vec());
        };
        let start = array_relative_index(start, sparse.length);
        let end = array_relative_index(end, sparse.length).max(start);
        let stored_end = end.min(data.elements.len());
        let (elements, states) = if start < stored_end {
            (
                data.elements[start..stored_end].to_vec(),
                sparse.states[start..stored_end].to_vec(),
            )
        } else {
            (Vec::new(), Vec::new())
        };
        // Tail entries only exist past the stored elements, and `end` may lie
        // before the first of them.
        let tail_undefined = slice_indices(&sparse.tail_undefined, start, end);
        let mut tail_values = SparseTail::new();
        let mut next = start;
        while let Some((index, value)) = sparse.tail_values.next(next) {
            if index >= end {
                break;
            }
            tail_values.insert(index - start, value.clone());
            next = index + 1;
        }
        let mut copy = ArrayData {
            elements,
            auxiliary: None,
            properties: None, symbols: None,
            view: None,
            sparse: Some(Box::new(ArraySparse {
                length: end - start,
                states,
                tail_undefined,
                tail_values,
            })),
        };
        copy.normalize_sparse();
        Gc::new(copy)
    })
}

/// A checked-dynamic undefined needle also matches holes and explicit undefined.
pub fn array_includes_missing_by<T: ArrayElement>(
    array: &JsArray<T>,
    needle: &T,
    undefined: bool,
    equal: impl Fn(&T, &T) -> bool,
) -> bool {
    if undefined
        && array.with(|data| {
            data.view.is_none()
                && data.sparse.as_ref().is_some_and(|sparse| {
                    sparse.states.contains(&ARRAY_UNDEFINED)
                        || sparse.states.contains(&ARRAY_HOLE)
                        || sparse.length > sparse.states.len() + sparse.tail_values.values.len()
                })
        })
    {
        return true;
    }
    array_includes_by(array, needle, equal)
}

/// Enumerable indexed properties, excluding holes and the array's length.
/// Sparse length growth must not allocate or scan the missing index range.
pub fn array_own_index_keys<T: ArrayElement>(array: &JsArray<T>) -> Vec<JsString> {
    if let Some(view) = array_view(array) {
        return view.own_index_keys();
    }
    array.with(|data| {
        let stored = data.elements.len();
        let Some(sparse) = &data.sparse else {
            return index_keys(stored, None);
        };
        let positions = &sparse.tail_values.positions;
        index_keys(
            stored,
            Some((&sparse.states, &sparse.tail_undefined, positions)),
        )
    })
}

/// Key lists do not depend on the element type. Sharing this body keeps a
/// program with hundreds of array types from compiling one copy per type.
fn index_keys(
    stored: usize,
    sparse: Option<(&[u8], &SparseIndices, &SparsePositions)>,
) -> Vec<JsString> {
    let mut indices = Vec::new();
    match sparse {
        None => indices.extend(0..stored),
        Some((states, undefined, positions)) => {
            indices.extend(
                (0..stored)
                    .filter(|index| states.get(*index).is_some_and(|state| *state != ARRAY_HOLE)),
            );
            indices.extend(undefined.iter().copied());
            indices.extend(positions.keys().copied());
        }
    }
    indices.sort_unstable();
    indices
        .into_iter()
        .map(|index| index.to_string().into())
        .collect()
}

/// Concat preserves holes, unlike iterator-based push/spread.
pub fn array_concat_from<T: ArrayElement>(array: &JsArray<T>, source: &JsArray<T>) -> f64 {
    let (length, slots) = source.with(|data| {
        if let Some(view) = &data.view {
            return (
                view.len(),
                (0..view.len() as usize)
                    .map(|index| (index, Some(view.get(index as f64))))
                    .collect::<Vec<_>>(),
            );
        }
        let mut slots = (0..data.elements.len())
            .filter_map(|index| match data.slot_state(index) {
                ARRAY_VALUE => Some((index, Some(data.elements[index].clone()))),
                ARRAY_UNDEFINED => Some((index, None)),
                _ => None,
            })
            .collect::<Vec<_>>();
        if let Some(sparse) = &data.sparse {
            slots.extend(sparse.tail_undefined.iter().map(|index| (*index, None)));
            let mut next = 0;
            while let Some((index, value)) = sparse.tail_values.next(next) {
                slots.push((index, Some(value.clone())));
                next = index + 1;
            }
        }
        (data.logical_len() as f64, slots)
    });
    let offset = array_len(array);
    if offset + length > f64::from(u32::MAX) {
        throw_range_error("Invalid array length".to_owned());
    }
    for (index, value) in slots {
        match value {
            Some(value) => array_set(array, offset + index as f64, value),
            None => array_set_undefined(array, offset + index as f64),
        }
    }
    array_set_length(array, offset + length);
    offset + length
}
