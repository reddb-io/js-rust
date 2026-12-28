//! Positions of classes, globals and initializers by name.
//!
//! A module of a bundled program has thousands of each. Outside validation a
//! position is only a hint that is checked against the module, because a pass
//! may have edited it. Validation holds the module unchanged, so there an
//! absent name is absent and results about types can be kept.
use super::*;
use std::sync::{Arc, Mutex};

#[derive(Debug, Default)]
struct Tables {
    classes: HashMap<String, usize>,
    globals: HashMap<String, usize>,
    initializers: HashMap<String, (usize, usize)>,
    symbol_methods: Mutex<HashMap<Type, bool>>,
    valid_types: Mutex<std::collections::HashSet<Type>>,
}

#[derive(Debug, Default)]
struct State {
    tables: Option<Arc<Tables>>,
    validating: bool,
}

#[derive(Debug, Default)]
pub struct Lookup(Mutex<State>);

impl Clone for Lookup {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// Validation of one module; its tables describe the module exactly.
pub(super) struct Validation<'a>(&'a Lookup);

impl Drop for Validation<'_> {
    fn drop(&mut self) {
        self.0.state().validating = false;
    }
}

impl Lookup {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Module {
    pub(super) fn begin_validation(&self) -> Validation<'_> {
        let tables = Arc::new(self.build_tables());
        *self.lookup.state() = State {
            tables: Some(tables),
            validating: true,
        };
        Validation(&self.lookup)
    }

    fn build_tables(&self) -> Tables {
        let mut tables = Tables::default();
        for (index, class) in self.classes.iter().enumerate() {
            tables.classes.entry(class.name.clone()).or_insert(index);
        }
        for (index, global) in self.globals.iter().enumerate() {
            tables.globals.entry(global.id.clone()).or_insert(index);
        }
        for (index, function) in self.functions.iter().enumerate() {
            for (position, stmt) in function.body.iter().enumerate() {
                if let Stmt::Assign {
                    local_id,
                    initializes_global: true,
                    ..
                } = stmt
                {
                    tables
                        .initializers
                        .entry(local_id.clone())
                        .or_insert((index, position));
                }
            }
        }
        tables
    }

    fn tables(&self) -> (Arc<Tables>, bool) {
        let mut state = self.lookup.state();
        let validating = state.validating;
        let tables = state
            .tables
            .get_or_insert_with(|| Arc::new(self.build_tables()));
        (tables.clone(), validating)
    }

    pub fn class(&self, name: &str) -> Option<&Class> {
        let (tables, exact) = self.tables();
        let found = tables
            .classes
            .get(name)
            .and_then(|index| self.classes.get(*index))
            .filter(|class| class.name == name);
        if found.is_some() || exact {
            return found;
        }
        self.classes.iter().find(|class| class.name == name)
    }

    pub fn global(&self, id: &str) -> Option<&Global> {
        let (tables, exact) = self.tables();
        let found = tables
            .globals
            .get(id)
            .and_then(|index| self.globals.get(*index))
            .filter(|global| global.id == id);
        if found.is_some() || exact {
            return found;
        }
        self.globals.iter().find(|global| global.id == id)
    }

    pub fn initializer(&self, id: &str) -> Option<&Stmt> {
        let initializes = |stmt: &&Stmt| matches!(stmt, Stmt::Assign { local_id, initializes_global: true, .. } if local_id == id);
        let (tables, exact) = self.tables();
        let found = tables
            .initializers
            .get(id)
            .and_then(|(function, position)| self.functions.get(*function)?.body.get(*position))
            .filter(initializes);
        if found.is_some() || exact {
            return found;
        }
        self.functions
            .iter()
            .flat_map(|function| &function.body)
            .find(initializes)
    }

    /// Whether erasing the type would lose a symbol method.
    pub(super) fn has_symbol_methods(&self, ty: &Type) -> bool {
        let (tables, exact) = self.tables();
        let results = || {
            tables
                .symbol_methods
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        if exact && let Some(result) = results().get(ty) {
            return *result;
        }
        let result = symbol_methods::contains_symbol_methods(ty, self);
        if exact {
            results().insert(ty.clone(), result);
        }
        result
    }

    /// `valid_type` for a type that is not part of another one.
    pub(super) fn valid_root_type(&self, ty: &Type) -> bool {
        let (tables, exact) = self.tables();
        let proven = || {
            tables
                .valid_types
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        if exact && proven().contains(ty) {
            return true;
        }
        let valid = self.valid_type(ty.clone(), &mut vec![]);
        if exact && valid {
            proven().insert(ty.clone());
        }
        valid
    }
}
