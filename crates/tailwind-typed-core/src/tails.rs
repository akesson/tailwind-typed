//! Where a `tw_fmt!` argument's classes come from: the expressions in tail
//! position (an `if`/`match` branch, a block's last expression, `Some(…)`,
//! `.then_some(…)`, `.then(|| …)`). The macro checks the string literals
//! there as class lists; `cargo tw` finds them for `fmt` and `inline`.

use syn::Expr;

/// Calls `leaf` on every expression in tail position of `e`. An `if` without
/// `else` makes the whole expression an `Option`: every other tail becomes
/// `Some(tail)` and the `if` gets `else { None }`, so a branch can be a class
/// list (`if full { "w-full" }`, `if a { "x" } else if b { "y" }`).
pub fn visit(e: &mut Expr, leaf: &mut dyn FnMut(&mut Expr)) {
    let optional = has_bare_if(e);
    walk(e, optional, leaf);
}

fn walk(e: &mut Expr, optional: bool, leaf: &mut dyn FnMut(&mut Expr)) {
    match e {
        Expr::If(i) => {
            block(&mut i.then_branch, optional, leaf);
            match &mut i.else_branch {
                Some((_, els)) => walk(els, optional, leaf),
                None if tail(&i.then_branch).is_some() => {
                    i.else_branch =
                        Some((Default::default(), Box::new(syn::parse_quote!({ ::core::option::Option::None }))))
                }
                None => {}
            }
        }
        Expr::Match(m) => m.arms.iter_mut().for_each(|a| walk(&mut a.body, optional, leaf)),
        Expr::Block(b) => block(&mut b.block, optional, leaf),
        Expr::Paren(p) => walk(&mut p.expr, optional, leaf),
        Expr::Group(g) => walk(&mut g.expr, optional, leaf),
        Expr::Reference(r) => walk(&mut r.expr, optional, leaf),
        // Already an `Option`; what it holds is a tail of its own.
        Expr::Call(c) if c.args.len() == 1 && matches!(&*c.func, Expr::Path(p) if p.path.is_ident("Some")) => {
            visit(&mut c.args[0], leaf)
        }
        Expr::MethodCall(mc) if mc.args.len() == 1 && mc.method == "then_some" => visit(&mut mc.args[0], leaf),
        Expr::MethodCall(mc) if mc.args.len() == 1 && mc.method == "then" => match &mut mc.args[0] {
            Expr::Closure(c) => visit(&mut c.body, leaf),
            other => leaf(other),
        },
        Expr::Path(p) if p.path.is_ident("None") => leaf(e),
        other => {
            leaf(other);
            if optional {
                *other = syn::parse_quote!(::core::option::Option::Some(#other));
            }
        }
    }
}

fn block(b: &mut syn::Block, optional: bool, leaf: &mut dyn FnMut(&mut Expr)) {
    if let Some(syn::Stmt::Expr(tail, None)) = b.stmts.last_mut() {
        walk(tail, optional, leaf)
    }
}

fn tail(b: &syn::Block) -> Option<&Expr> {
    match b.stmts.last() {
        Some(syn::Stmt::Expr(tail, None)) => Some(tail),
        _ => None,
    }
}

/// Whether an `if` among `e`'s branches (not inside a `Some(…)`) has a value
/// but no `else`.
fn has_bare_if(e: &Expr) -> bool {
    match e {
        Expr::If(i) => match &i.else_branch {
            None => tail(&i.then_branch).is_some(),
            Some((_, els)) => tail(&i.then_branch).is_some_and(has_bare_if) || has_bare_if(els),
        },
        Expr::Match(m) => m.arms.iter().any(|a| has_bare_if(&a.body)),
        Expr::Block(b) => tail(&b.block).is_some_and(has_bare_if),
        Expr::Paren(p) => has_bare_if(&p.expr),
        Expr::Group(g) => has_bare_if(&g.expr),
        Expr::Reference(r) => has_bare_if(&r.expr),
        _ => false,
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
    use quote::ToTokens;

    #[test]
    fn bare_if_makes_every_branch_optional() {
        let mut e: syn::Expr = syn::parse_quote!(match s {
            A =>
                if a {
                    "a"
                } else if b {
                    X
                },
            B => None,
            C => x.then_some("c"),
            D => "d",
        });
        super::visit(&mut e, &mut |_| {});
        let got = e.to_token_stream().to_string().replace(":: core :: option :: Option :: ", "");
        let want: syn::Expr = syn::parse_quote!(match s {
            A =>
                if a {
                    Some("a")
                } else if b {
                    Some(X)
                } else {
                    None
                },
            B => None,
            C => x.then_some("c"),
            D => Some("d"),
        });
        assert_eq!(got, want.to_token_stream().to_string());
    }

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
