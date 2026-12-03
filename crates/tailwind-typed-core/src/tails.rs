//! Where a `tw_fmt!` argument's classes come from: the expressions in tail
//! position (an `if`/`match` branch, a block's last expression, `Some(…)`,
//! `.then_some(…)`, `.then(|| …)`). The macro checks the string literals
//! there as class lists; `cargo tw` finds them for `fmt` and `inline`.

use syn::Expr;

/// Calls `leaf` on every expression in tail position of `e`. An `if` without
/// `else` becomes `if c { Some(x) } else { None }`, so its branch can be a
/// class list (`if full { "w-full" }`).
pub fn visit(e: &mut Expr, leaf: &mut dyn FnMut(&mut Expr)) {
    match e {
        Expr::If(i) => {
            block(&mut i.then_branch, leaf);
            match &mut i.else_branch {
                Some((_, els)) => visit(els, leaf),
                None => {
                    if let Some(syn::Stmt::Expr(tail, None)) = i.then_branch.stmts.last_mut() {
                        *tail = syn::parse_quote!(::core::option::Option::Some(#tail));
                        i.else_branch =
                            Some((Default::default(), Box::new(syn::parse_quote!({ ::core::option::Option::None }))));
                    }
                }
            }
        }
        Expr::Match(m) => m.arms.iter_mut().for_each(|a| visit(&mut a.body, leaf)),
        Expr::Block(b) => block(&mut b.block, leaf),
        Expr::Paren(p) => visit(&mut p.expr, leaf),
        Expr::Group(g) => visit(&mut g.expr, leaf),
        Expr::Reference(r) => visit(&mut r.expr, leaf),
        Expr::Call(c) if c.args.len() == 1 && matches!(&*c.func, Expr::Path(p) if p.path.is_ident("Some")) => {
            visit(&mut c.args[0], leaf)
        }
        Expr::MethodCall(mc) if mc.args.len() == 1 && mc.method == "then_some" => visit(&mut mc.args[0], leaf),
        Expr::MethodCall(mc) if mc.args.len() == 1 && mc.method == "then" => match &mut mc.args[0] {
            Expr::Closure(c) => visit(&mut c.body, leaf),
            other => leaf(other),
        },
        other => leaf(other),
    }
}

fn block(b: &mut syn::Block, leaf: &mut dyn FnMut(&mut Expr)) {
    if let Some(syn::Stmt::Expr(tail, None)) = b.stmts.last_mut() {
        visit(tail, leaf)
    }
}

/// The string literals among `e`'s tails (with their source spans).
pub fn literals(e: &Expr) -> Vec<syn::LitStr> {
    let mut out = Vec::new();
    visit(&mut e.clone(), &mut |t| {
        if let Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) = t {
            out.push(s.clone());
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::literals;

    #[test]
    fn finds_tail_literals() {
        let e: syn::Expr = syn::parse_quote!(match s {
            A =>
                if x {
                    "a"
                } else if y {
                    "b"
                } else {
                    BASE
                },
            B => {
                let _ = "not a tail";
                "c"
            }
            C => x.then_some("d"),
            D => x.then(|| "e"),
            E => Some(&("f")),
            F =>
                if x {
                    "g"
                },
        });
        let found: Vec<String> = literals(&e).iter().map(|l| l.value()).collect();
        assert_eq!(found, ["a", "b", "c", "d", "e", "f", "g"]);
    }
}
