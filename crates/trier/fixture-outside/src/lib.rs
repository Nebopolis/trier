//! Macros from outside the fixture's checkout. Each but `own` writes sites whose tokens all take the place of a token it is given, as `tokio::test` does.

use proc_macro::{Group, Span, TokenStream, TokenTree};

/// `code` with every token at `span`.
fn at(code: &str, span: Span) -> TokenStream {
    placed(code.parse().unwrap_or_default(), span)
}

/// `stream` with every token at `span`.
fn placed(stream: TokenStream, span: Span) -> TokenStream {
    (stream.into_iter())
        .map(|tree| {
            let mut tree = match tree {
                TokenTree::Group(group) => {
                    TokenTree::Group(Group::new(group.delimiter(), placed(group.stream(), span)))
                }
                tree => tree,
            };
            tree.set_span(span);
            tree
        })
        .collect()
}

/// The place of the last token of `code`.
fn last(code: &TokenStream) -> Span {
    (code.clone().into_iter().last()).map_or_else(Span::call_site, |tree| tree.span())
}

/// Adds a switch-off to the item it is given.
#[proc_macro_attribute]
pub fn attr(_args: TokenStream, item: TokenStream) -> TokenStream {
    let mut out = at("#[allow(unused_variables)]", last(&item));
    out.extend(item);
    out
}

/// Adds a constant with a switch-off beside the type it is given.
#[proc_macro_derive(Outside)]
pub fn derive(item: TokenStream) -> TokenStream {
    at("#[allow(dead_code)] const _: () = ();", last(&item))
}

/// A statement with a switch-off and an `unwrap`.
#[proc_macro]
pub fn stmt(input: TokenStream) -> TokenStream {
    at(
        "#[allow(unused_variables)] let unused = Some(0).unwrap();",
        last(&input),
    )
}

/// A `panic!`, a disallowed read and a match with a catch-all over the enum it is given.
#[proc_macro]
pub fn borrowed(input: TokenStream) -> TokenStream {
    let code = format!(
        "{{ if false {{ panic!(\"borrowed\") }} let _ = std::fs::read_to_string(\"borrowed\"); match {input} {{ Kind::A => {{}} _ => {{}} }} }}"
    );
    at(&code, last(&input))
}

/// Adds a global and a re-export beside the item it is given.
#[proc_macro_attribute]
pub fn state(_args: TokenStream, item: TokenStream) -> TokenStream {
    let span = last(&item);
    let mut out = item;
    out.extend(at(
        "static BORROWED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0); pub use std::cmp::max as borrowed_max;",
        span,
    ));
    out
}

/// Adds, at the macro's own places, a function with a disallowed read beside the item it is given.
#[proc_macro_attribute]
pub fn own(_args: TokenStream, item: TokenStream) -> TokenStream {
    let mut out = item;
    out.extend(at(
        "fn own_read() -> Option<String> { std::fs::read_to_string(\"own\").ok() }",
        Span::call_site(),
    ));
    out
}
