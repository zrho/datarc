//! Example immutable compiler AST built with `#[datarc::tagged]` and `#[datarc::record]`.

use std::collections::HashSet;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
enum BinOp {
    Add,
    Mul,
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

#[datarc::tagged]
#[derive(Debug, PartialEq, Eq, Hash)]
#[datarc(eq(ptr_eq))]
enum Expr {
    Unit,
    Int(IntLit),
    Ident(Ident),
    Binary(Binary),
    Call(Call),
}

fn eval(expr: &Expr) -> i64 {
    match expr.as_enum() {
        ExprRef::Unit | ExprRef::Ident(_) => 0,
        ExprRef::Int(lit) => *lit.value(),
        ExprRef::Binary(bin) => match bin.op() {
            BinOp::Add => eval(bin.lhs()) + eval(bin.rhs()),
            BinOp::Mul => eval(bin.lhs()) * eval(bin.rhs()),
        },
        ExprRef::Call(call) => call.args().iter().map(eval).sum(),
    }
}

fn callee_name(expr: &Expr) -> Option<&str> {
    match expr.as_enum() {
        ExprRef::Call(call) => match call.callee().as_enum() {
            ExprRef::Ident(ident) => Some(ident.name()),
            _ => None,
        },
        _ => None,
    }
}

fn main() {
    let two: Expr = IntLit::new(2).into();
    let four: Expr = Binary::new(BinOp::Add, two.clone(), two).into();
    let ten: Expr = Binary::new(BinOp::Mul, IntLit::new(2).into(), IntLit::new(5).into()).into();
    let call: Expr = Call::new(
        Ident::new("sum").into(),
        [four.clone(), ten, Expr::from(ExprEnum::Unit)],
    )
    .into();

    assert_eq!(callee_name(&call), Some("sum"));
    assert_eq!(eval(&call), 14);

    let mut interner = HashSet::new();
    assert!(interner.insert(four.clone()));
    let duplicate: Expr = Binary::new(BinOp::Add, IntLit::new(2).into(), IntLit::new(2).into()).into();
    assert!(!interner.insert(duplicate));
    println!("{call:?} => {}", eval(&call));
}
