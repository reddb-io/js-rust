//! Editable library export. Work on the checked tree, before executable
//! reachability, helper synthesis and runtime specialization erase source APIs.
use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};
mod body;
mod graph;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Output {
    pub files: Vec<(PathBuf, String)>,
    pub sources: Vec<String>,
    pub dependencies: BTreeSet<String>,
    pub assumptions: BTreeSet<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scalar {
    Number,
    Text,
    Bool,
    Void,
    Unknown,
}
impl Scalar {
    fn rust(self) -> &'static str {
        match self {
            Self::Number => "f64",
            Self::Text => "String",
            Self::Bool => "bool",
            Self::Void => "()",
            Self::Unknown => unreachable!("resolved scalar"),
        }
    }
}

#[derive(Clone)]
struct FunctionInfo {
    node: Node,
    name: String,
    args: Vec<(String, Scalar)>,
    result: Scalar,
}

#[derive(Clone)]
enum Target {
    Local(usize),
    External(String),
}
#[derive(Clone)]
struct Import {
    target: Target,
    member: String,
}
struct Unit {
    file: Node,
    path: String,
    relative: PathBuf,
    ident: String,
    functions: BTreeMap<String, FunctionInfo>,
    constants: BTreeMap<String, Node>,
    imports: BTreeMap<String, Import>,
    exports: BTreeMap<String, String>,
}
struct Library<'a> {
    checker: &'a mut Checker,
    units: Vec<Unit>,
    dependencies: BTreeSet<String>,
    contracts: BTreeMap<(String, String), (String, Vec<Scalar>, Scalar)>,
    assumptions: BTreeSet<String>,
}

fn ident(s: &str) -> String {
    let mut id = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            id.push(c);
        } else {
            id.push_str(&format!("_u{:x}_", c as u32));
        }
    }
    if id.is_empty()
        || id.starts_with(|c: char| c.is_ascii_digit())
        || id == "_"
        || syn::parse_str::<syn::Ident>(&id).is_err()
        || matches!(id.as_str(), "gen" | "union" | "Dependencies" | "__deps")
    {
        id.insert_str(0, "js_");
    }
    id
}
fn strings(s: &str) -> Result<String, String> {
    let bytes = source_frontend::scanner_util::go_string_bytes(s);
    std::str::from_utf8(&bytes)
        .map(str::to_owned)
        .map_err(|_| "JSRN1200: invalid Unicode in rewrite".into())
}
fn block(content: &str) -> String {
    content
        .lines()
        .map(|line| {
            if line.is_empty() {
                "\n".to_owned()
            } else {
                format!("    {line}\n")
            }
        })
        .collect()
}
fn scalar(checker: &mut Checker, ty: TypeId) -> Scalar {
    if ty.is_nil() {
        return Scalar::Unknown;
    }
    let flags = checker.ty(ty).flags;
    if flags.intersects(TypeFlags::NUMBER_LIKE) {
        Scalar::Number
    } else if flags.intersects(TypeFlags::BOOLEAN_LIKE) {
        Scalar::Bool
    } else if flags.intersects(TypeFlags::STRING_LIKE) {
        Scalar::Text
    } else if flags.intersects(TypeFlags::VOID) {
        Scalar::Void
    } else {
        Scalar::Unknown
    }
}

pub(crate) fn translate(
    input: &Path,
    work: &Path,
    config: Option<&Path>,
    single: bool,
) -> Result<Output, String> {
    let loaded = crate::project::load(input, work, config)?;
    let _scope = source_frontend::core::enter_program(Some(loaded.checked));
    program::bind_all();
    pipeline::check_program(false)?;
    let source = path_for_frontend(input);
    let file = program::source_files()
        .into_iter()
        .find(|f| source_file_info(*f).file_name == source)
        .ok_or("JSRN0002: rewrite entry not loaded")?;
    program::with_type_checker_for_file(file, move |checker| {
        let mut lib = Library {
            checker,
            units: Vec::new(),
            dependencies: BTreeSet::new(),
            contracts: BTreeMap::new(),
            assumptions: BTreeSet::new(),
        };
        lib.add_file(file)?;
        lib.finish(single)
    })
}

impl Library<'_> {
    fn error(&self, owner: usize, node: Node, message: &str) -> String {
        format!(
            "JSRN1200: {}:{}..{}: {message}",
            self.units[owner].path,
            node.pos(),
            node.end()
        )
    }

    fn finish(mut self, single: bool) -> Result<Output, String> {
        let mut base = Path::new(&self.units[0].path)
            .parent()
            .ok_or("JSRN1200: missing source parent")?
            .to_owned();
        for unit in &self.units {
            while !Path::new(&unit.path).starts_with(&base) {
                if !base.pop() {
                    return Err("JSRN1200: sources on different volumes".into());
                }
            }
        }
        let mut used = BTreeSet::new();
        for (i, unit) in self.units.iter_mut().enumerate() {
            unit.relative = Path::new(&unit.path)
                .strip_prefix(&base)
                .unwrap()
                .with_extension("rs");
            if i > 0 {
                let name = ident(&unit.relative.file_stem().unwrap().to_string_lossy());
                let mut id = name.clone();
                let mut n = 1;
                while !used.insert(id.clone()) {
                    n += 1;
                    id = format!("{name}_{n}");
                }
                unit.ident = id;
            }
        }
        // A dependency adapter is threaded only through functions that call
        // external code directly or transitively, including recursive groups.
        let mut needs = BTreeSet::new();
        let mut bodies = Vec::new();
        loop {
            let before = needs.len();
            bodies.clear();
            for i in 0..self.units.len() {
                bodies.push(self.render(i, &mut needs)?);
            }
            if before == needs.len() {
                break;
            }
        }
        let mut header = String::new();
        for assumption in &self.assumptions {
            header.push_str(&format!("// Review: {assumption}\n"));
        }
        if !self.contracts.is_empty() {
            header.push_str("/// Implement these external calls in the target application.\npub trait Dependencies {\n");
            for ((package, member), (name, params, result)) in &self.contracts {
                let args = params
                    .iter()
                    .enumerate()
                    .map(|(i, t)| format!(", arg{i}: {}", t.rust()))
                    .collect::<String>();
                let ret = if *result == Scalar::Void {
                    String::new()
                } else {
                    format!(" -> {}", result.rust())
                };
                header.push_str(&format!(
                    "    /// {:?} export {:?}\n    fn {name}(&self{args}){ret};\n",
                    package, member
                ));
            }
            header.push_str("}\n\n");
        }
        let mut files = Vec::new();
        let entry = self.units[0].relative.clone();
        for (unit, body) in self.units.iter().zip(&bodies).skip(1) {
            if single {
                header.push_str(&format!("mod {} {{\n{}}}\n\n", unit.ident, block(body)));
            } else {
                let dir = entry.parent().unwrap();
                let mut common = dir;
                while !unit.relative.starts_with(common) {
                    common = common.parent().unwrap();
                }
                let up = "../".repeat(dir.strip_prefix(common).unwrap().components().count());
                let path = format!(
                    "{}{}",
                    up,
                    path_for_frontend(unit.relative.strip_prefix(common).unwrap())
                );
                header.push_str(&format!("#[path = {path:?}]\nmod {};\n", unit.ident));
                files.push((unit.relative.clone(), body.clone()));
            }
        }
        header.push_str(&bodies[0]);
        files.insert(0, (entry, header));
        Ok(Output {
            files,
            sources: self.units.into_iter().map(|u| u.path).collect(),
            dependencies: self.dependencies,
            assumptions: self.assumptions,
        })
    }
}
