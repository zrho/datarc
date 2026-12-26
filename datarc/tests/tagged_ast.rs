#![deny(unsafe_op_in_unsafe_fn)]

use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
enum BinOp {
    Add,
    Mul,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
enum UnOp {
    Neg,
}

#[datarc::record(tag = ExprTag::Int)]
#[derive(Debug, PartialEq, Eq, Hash)]
#[datarc(hash, eq(ptr_eq, hash))]
struct IntLit {
    value: i64,
}

#[datarc::record(tag = ExprTag::Ident)]
#[derive(Debug, PartialEq, Eq, Hash)]
#[datarc(hash, eq(ptr_eq, hash))]
struct Ident {
    #[datarc(len = u16)]
    name: str,
}

#[datarc::record(tag = ExprTag::Unary)]
#[derive(Debug, PartialEq, Eq, Hash)]
#[datarc(hash, eq(ptr_eq, hash))]
struct Unary {
    op: UnOp,
    operand: Expr,
}

#[datarc::record(tag = ExprTag::Binary)]
#[derive(Debug, PartialEq, Eq, Hash)]
#[datarc(hash, eq(ptr_eq, hash))]
struct Binary {
    op: BinOp,
    lhs: Expr,
    rhs: Expr,
}

#[datarc::record(tag = ExprTag::Call)]
#[derive(Debug, PartialEq, Eq, Hash)]
#[datarc(hash, eq(ptr_eq, hash))]
struct Call {
    callee: Expr,
    #[datarc(len = u16)]
    args: [Expr],
}

#[datarc::record(tag = ExprTag::Block)]
#[derive(Debug, PartialEq, Eq, Hash)]
#[datarc(hash, eq(ptr_eq, hash))]
struct Block {
    #[datarc(len = u32)]
    stmts: [Expr],
    result: Option<Expr>,
}

#[datarc::tagged]
#[derive(Debug, PartialEq, Eq, Hash)]
#[datarc(eq(ptr_eq))]
enum Expr {
    Unit,
    True,
    False,
    Int(IntLit),
    Ident(Ident),
    Unary(Unary),
    Binary(Binary),
    Call(Call),
    Block(Block),
}

fn eval(expr: &Expr) -> i64 {
    match expr.as_enum() {
        ExprRef::Unit | ExprRef::False => 0,
        ExprRef::True => 1,
        ExprRef::Int(lit) => *lit.value(),
        ExprRef::Ident(_) => 0,
        ExprRef::Unary(u) => match u.op() {
            UnOp::Neg => -eval(u.operand()),
        },
        ExprRef::Binary(b) => match b.op() {
            BinOp::Add => eval(b.lhs()) + eval(b.rhs()),
            BinOp::Mul => eval(b.lhs()) * eval(b.rhs()),
        },
        ExprRef::Call(c) => c.args().iter().map(eval).sum(),
        ExprRef::Block(b) => b.result().as_ref().map_or(0, eval),
    }
}

fn hash_of(v: &impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

/// Checks an immutable recursive compiler AST with inline variable-length arrays,
/// cached structural hashes, Option<Expr>, unit variants, and DAG sharing/hash-consing.
#[test]
fn recursive_compiler_ast_sharing_and_hash_consing() {
    assert_eq!(std::mem::size_of::<Expr>(), std::mem::size_of::<usize>());
    assert_eq!(
        std::mem::size_of::<Option<Expr>>(),
        std::mem::size_of::<usize>()
    );

    // Build a shared DAG (2^20 leaves represented in only 21 allocations!).
    let mut dag: Expr = IntLit::new(1).into();
    for _ in 0..20 {
        dag = Binary::new(BinOp::Add, dag.clone(), dag).into();
    }
    assert_eq!(eval(&dag), 1 << 20);

    // Build an identical second DAG independently and verify structural equality + hash-consing.
    let mut dag2: Expr = IntLit::new(1).into();
    for _ in 0..20 {
        dag2 = Binary::new(BinOp::Add, dag2.clone(), dag2).into();
    }
    assert!(!dag.ptr_eq(&dag2));
    assert_eq!(dag, dag2);
    assert_eq!(hash_of(&dag), hash_of(&dag2));
    assert_eq!(hash_of(&dag), hash_of(&dag.as_enum()));
    assert_eq!(hash_of(&dag), hash_of(&dag.to_enum()));

    // Intern into a HashSet to deduplicate structurally equal expressions.
    let mut interner: HashSet<Expr> = HashSet::new();
    assert!(interner.insert(dag.clone()));
    assert!(!interner.insert(dag2.clone()));

    let callee: Expr = Ident::new("sum").into();
    let call: Expr = Call::new(
        callee.clone(),
        [
            Binary::new(BinOp::Mul, IntLit::new(3).into(), IntLit::new(1).into()).into(),
            Unary::new(UnOp::Neg, IntLit::new(1).into()).into(),
            Expr::from(ExprEnum::True),
        ],
    )
    .into();
    let block: Expr = Block::new(
        [Expr::from(ExprEnum::Unit), Expr::from(ExprEnum::False)],
        Some(call.clone()),
    )
    .into();
    assert_eq!(eval(&block), 3);

    // Borrowed string escapes through nested `as_enum()` calls.
    fn callee_name(expr: &Expr) -> Option<&str> {
        match expr.as_enum() {
            ExprRef::Block(b) => b.result().as_ref().and_then(callee_name),
            ExprRef::Call(c) => match c.callee().as_enum() {
                ExprRef::Ident(id) => Some(id.name()),
                _ => None,
            },
            _ => None,
        }
    }
    assert_eq!(callee_name(&block), Some("sum"));
}

// Verify every node in a shared recursive DAG drops exactly once.
struct DropCounter(Arc<AtomicUsize>);
impl Drop for DropCounter {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

#[datarc::record(tag = DagTag::Node)]
struct DagNode {
    _drop: DropCounter,
    children: [Dag],
}

#[datarc::tagged]
enum Dag {
    Leaf,
    Node(DagNode),
}

#[test]
fn shared_recursive_dag_drops_every_allocation_once() {
    let drops = Arc::new(AtomicUsize::new(0));
    let mut current = Dag::from(DagEnum::Leaf);
    for _ in 0..16 {
        current = DagNode::new(DropCounter(drops.clone()), [current.clone(), current]).into();
    }
    assert_eq!(drops.load(Ordering::Relaxed), 0);
    drop(current);
    assert_eq!(drops.load(Ordering::Relaxed), 16);
}

// Generic mutually recursive tagged enum + record with Debug, PartialEq, Eq, Hash.
#[datarc::record(tag = GenericAstTag::Node)]
#[derive(Debug, PartialEq, Eq, Hash)]
struct GenericNode<'a, T> {
    label: &'a str,
    meta: T,
    children: [GenericAst<'a, T>],
}

#[datarc::tagged]
#[derive(Debug, PartialEq, Eq, Hash)]
enum GenericAst<'a, T> {
    Empty,
    Node(GenericNode<'a, T>),
}

#[test]
fn generic_mutually_recursive_ast_supports_standard_traits() {
    let root_label = String::from("root");
    let leaf = GenericAst::from(GenericNode::new("leaf", 1u32, []));
    let tree = GenericAst::from(GenericNode::new(
        root_label.as_str(),
        2u32,
        [leaf.clone(), GenericAst::from(GenericAstEnum::Empty)],
    ));
    let same = GenericAst::from(GenericNode::new(
        root_label.as_str(),
        2u32,
        [
            GenericAst::from(GenericNode::new("leaf", 1u32, [])),
            GenericAst::from(GenericAstEnum::Empty),
        ],
    ));
    assert_eq!(tree, same);
    assert_eq!(hash_of(&tree), hash_of(&same));
    assert!(format!("{tree:?}").contains("root"));
}
