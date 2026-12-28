// A traced projection retains the typed array as its sole storage. Scalar
// accesses convert one element; they never clone the array or synchronize a
// mirror. Function pointers cannot hide untraced captures from the collector.
trait ArrayView<T: ArrayElement>: Trace {
    fn source(&self) -> &dyn std::any::Any;
    fn identity(&self) -> usize;
    fn weak_key(&self) -> WeakKey;
    fn was_weak_key(&self) -> bool;
    fn raw(&self) -> Option<JsArray<T>>;
    fn is_template_frozen(&self) -> bool;
    fn regex_metadata(&self) -> Option<(f64, JsString)>;
    fn regex_groups(&self) -> Option<Vec<(JsString, usize)>>;
    fn regex_group_values(&self) -> Option<RegexGroupValues>;
    fn len(&self) -> f64;
    fn state(&self, index: f64) -> f64;
    fn next_present(&self, start: f64) -> f64;
    fn own_index_keys(&self) -> Vec<JsString>;
    fn property_get(&self, key: &JsString) -> Option<T>;
    fn property_has(&self, key: &JsString) -> bool;
    fn property_keys(&self) -> Vec<JsString>;
    fn property_set(&self, key: JsString, value: T);
    fn symbol_get(&self, key: &JsSymbol) -> Option<Rc<dyn std::any::Any>>;
    fn symbol_set(&self, key: JsSymbol, value: Rc<dyn std::any::Any>);
    fn get(&self, index: f64) -> T;
    fn set(&self, index: f64, value: T);
    fn set_undefined(&self, index: f64);
    fn delete(&self, index: f64);
    fn push(&self, value: T) -> f64;
    fn pop(&self) -> T;
    fn shift_optional(&self) -> Option<T>;
    fn slice(&self, start: f64, end: f64) -> JsArray<T>;
    fn splice(&self, start: f64, count: f64, items: Vec<T>) -> Vec<T>;
    fn reverse(&self);
    fn fill(&self, value: T, start: f64, end: f64);
    fn copy_within(&self, target: f64, start: f64, end: f64);
}

struct MappedArray<S: ArrayElement, T: ArrayElement> {
    source: JsArray<S>,
    read: fn(S) -> T,
    write: fn(T) -> S,
}

impl<S: ArrayElement, T: ArrayElement> Trace for MappedArray<S, T> {
    fn trace(&self, tracer: &mut Tracer<'_>) { tracer.edge(&self.source); }
}

impl<S: ArrayElement, T: ArrayElement> ArrayView<T> for MappedArray<S, T> {
    fn source(&self) -> &dyn std::any::Any { &self.source }
    fn identity(&self) -> usize { array_identity(&self.source) }
    fn weak_key(&self) -> WeakKey { array_weak_key(&self.source) }
    fn was_weak_key(&self) -> bool { array_was_weak_key(&self.source) }
    fn raw(&self) -> Option<JsArray<T>> {
        array_raw(&self.source).map(|source| array_mapped(source, self.read, self.write))
    }
    fn is_template_frozen(&self) -> bool { array_is_template_frozen(&self.source) }
    fn regex_metadata(&self) -> Option<(f64, JsString)> { array_regex_metadata(&self.source) }
    fn regex_groups(&self) -> Option<Vec<(JsString, usize)>> { array_regex_groups(&self.source) }
    fn regex_group_values(&self) -> Option<RegexGroupValues> { array_regex_group_values(&self.source) }
    fn len(&self) -> f64 { array_len(&self.source) }
    fn state(&self, index: f64) -> f64 { array_state(&self.source, index) }
    fn next_present(&self, start: f64) -> f64 { array_next_present(&self.source, start) }
    fn own_index_keys(&self) -> Vec<JsString> { array_own_index_keys(&self.source) }
    fn property_get(&self, key: &JsString) -> Option<T> { array_property_get(&self.source, key).map(self.read) }
    fn property_has(&self, key: &JsString) -> bool { array_property_has(&self.source, key) }
    fn property_keys(&self) -> Vec<JsString> { array_property_keys(&self.source) }
    fn property_set(&self, key: JsString, value: T) { array_property_set(&self.source, key, (self.write)(value)); }
    fn symbol_get(&self, key: &JsSymbol) -> Option<Rc<dyn std::any::Any>> { array_symbol_get(&self.source, key) }
    fn symbol_set(&self, key: JsSymbol, value: Rc<dyn std::any::Any>) { array_symbol_set(&self.source, key, value); }
    fn get(&self, index: f64) -> T { (self.read)(array_get(&self.source, index)) }
    fn set(&self, index: f64, value: T) { array_set(&self.source, index, (self.write)(value)); }
    fn set_undefined(&self, index: f64) { array_set_undefined(&self.source, index); }
    fn delete(&self, index: f64) { array_delete(&self.source, index); }
    fn push(&self, value: T) -> f64 { array_push(&self.source, (self.write)(value)) }
    fn pop(&self) -> T { (self.read)(array_pop(&self.source)) }
    fn shift_optional(&self) -> Option<T> { array_shift_optional(&self.source).map(self.read) }
    fn slice(&self, start: f64, end: f64) -> JsArray<T> {
        array_mapped(array_slice(&self.source, start, end), self.read, self.write)
    }
    fn splice(&self, start: f64, count: f64, items: Vec<T>) -> Vec<T> {
        let items = items.into_iter().map(self.write).collect();
        let removed = array_splice_with_items(&self.source, start, count, items);
        array_values(&removed).into_iter().map(self.read).collect()
    }
    fn reverse(&self) { array_reverse(&self.source); }
    fn fill(&self, value: T, start: f64, end: f64) {
        array_fill(&self.source, (self.write)(value), start, end);
    }
    fn copy_within(&self, target: f64, start: f64, end: f64) {
        array_copy_within(&self.source, target, start, end);
    }
}

impl<T: ArrayElement> ArrayData<T> {
    // Borrow ordinary Vec storage; materialize only for bulk readers of a view.
    #[track_caller]
    fn elements(&self) -> std::borrow::Cow<'_, [T]> {
        self.require_dense("reading array values");
        match &self.view {
            None => std::borrow::Cow::Borrowed(&self.elements),
            Some(view) => std::borrow::Cow::Owned(
                (0..view.len() as usize).map(|index| view.get(index as f64)).collect(),
            ),
        }
    }
}

fn array_view<T: ArrayElement>(array: &JsArray<T>) -> Option<Rc<dyn ArrayView<T>>> {
    array.with(|data| data.view.clone())
}

pub fn array_identity<T: ArrayElement>(array: &JsArray<T>) -> usize {
    array.with(|data| data.view.as_ref().map_or_else(|| array.identity(), |view| view.identity()))
}

/// The key every projection of one array shares in weak collections.
pub fn array_weak_key<T: ArrayElement>(array: &JsArray<T>) -> WeakKey {
    match array_view(array) {
        Some(view) => view.weak_key(),
        None => WeakKey::new(array),
    }
}

pub fn array_was_weak_key<T: ArrayElement>(array: &JsArray<T>) -> bool {
    match array_view(array) {
        Some(view) => view.was_weak_key(),
        None => array.was_weak_key(),
    }
}

pub fn array_mapped<S: ArrayElement, T: ArrayElement>(
    source: JsArray<S>, read: fn(S) -> T, write: fn(T) -> S,
) -> JsArray<T> {
    Gc::new(ArrayData {
        elements: Vec::new(), auxiliary: None, properties: None, symbols: None, sparse: None,
        view: Some(Rc::new(MappedArray { source, read, write })),
    })
}

/// Recover the original typed storage without decoding or copying its elements.
pub fn array_mapped_source<S: ArrayElement, T: ArrayElement>(array: &JsArray<T>) -> Option<JsArray<S>> {
    let direct: &dyn std::any::Any = array;
    array.with(|data| data.view.as_ref()?.source().downcast_ref::<JsArray<S>>().cloned())
        .or_else(|| direct.downcast_ref::<JsArray<S>>().cloned())
}

// Reuse the optional auxiliary slot: ordinary arrays pay no extra field
// for regex metadata, and typed/dynamic projections share its identity.
fn array_set_regex_metadata<T: ArrayElement>(
    array: &JsArray<T>, index: f64, input: JsString, groups: Vec<(JsString, usize)>,
    named: Vec<(JsString, Option<JsString>)>,
) {
    array.with_mut(|data| data.auxiliary = Some(Rc::new(ArrayAux::RegexMatch { index, input, groups, named })));
}

pub type RegexGroupValues = (WeakKey, Vec<(JsString, Option<JsString>)>);

// Keep the values from the match even if a numbered slot is overwritten before
// the first groups read. Mapped arrays use the original row as the cache key.
pub fn array_regex_group_values<T: ArrayElement>(array: &JsArray<T>) -> Option<RegexGroupValues> {
    array.with(|data| match &data.view {
        Some(view) => view.regex_group_values(),
        None => match data.auxiliary.as_deref() {
            Some(ArrayAux::RegexMatch { named, .. }) => Some((WeakKey::new(array), named.clone())),
            _ => None,
        },
    })
}

pub fn array_regex_metadata<T: ArrayElement>(array: &JsArray<T>) -> Option<(f64, JsString)> {
    array.with(|data| match &data.view {
        Some(view) => view.regex_metadata(),
        None => match data.auxiliary.as_deref() {
            Some(ArrayAux::RegexMatch { index, input, .. }) => Some((*index, input.clone())),
            _ => None,
        },
    })
}

pub fn array_regex_groups<T: ArrayElement>(array: &JsArray<T>) -> Option<Vec<(JsString, usize)>> {
    array.with(|data| match &data.view {
        Some(view) => view.regex_groups(),
        None => match data.auxiliary.as_deref() {
            Some(ArrayAux::RegexMatch { groups, .. }) if !groups.is_empty() => Some(groups.clone()),
            _ => None,
        },
    })
}
