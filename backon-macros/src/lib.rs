//! Attribute macros that integrate with the `backon` retry library.
//!
//! # Overview
//!
//! This crate provides the `#[backon]` attribute for free functions and inherent
//! methods. Annotated items are rewritten so their bodies execute inside the
//! `backon` retry pipeline, matching the fluent builder style from the runtime
//! crate without hand-written closures.
//!
//! The macro inspects the target signature to decide whether to call
//! [`Retryable`](backon::Retryable) or [`BlockingRetryable`](backon::BlockingRetryable).
//! When `context = true` is supplied, it switches to the corresponding `*_WithContext`
//! traits so the arguments are preserved across retries.
//!
//! # Usage
//!
//! ```
//! use std::time::Duration;
//!
//! use backon_macros::backon;
//!
//! #[derive(Debug)]
//! enum ExampleError {
//!     Temporary,
//!     Fatal,
//! }
//!
//! fn should_retry(err: &ExampleError) -> bool {
//!     matches!(err, ExampleError::Temporary)
//! }
//!
//! fn log_retry(err: &ExampleError, dur: Duration) {
//!     println!("retrying after {dur:?}: {err:?}");
//! }
//!
//! #[backon(
//!     backoff = backon::ExponentialBuilder::default,
//!     sleep = tokio::time::sleep,
//!     when = should_retry,
//!     notify = log_retry
//! )]
//! async fn fetch() -> Result<String, ExampleError> {
//!     Ok("value".to_string())
//! }
//!
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() -> Result<(), ExampleError> {
//!     let value = fetch().await?;
//!     println!("{value}");
//!     Ok(())
//! }
//! ```
//!
//! # Parameters
//!
//! * `backoff = path` – Builder that creates a backoff strategy. Defaults to
//!   `backon::ExponentialBuilder::default`.
//! * `sleep = path` – Sleeper function used for async or blocking retries.
//! * `when = path` – Predicate that filters retryable errors.
//! * `notify = path` – Callback invoked before each sleep.
//! * `adjust = path` – Async-only hook that can override the delay.
//! * `context = true` – Capture inputs into a context tuple and use the
//!   `RetryableWithContext` traits.
//!
//! # Limitations
//!
//! * Methods that take `&mut self` or own `self` are not generated; fallback to
//!   manual `RetryableWithContext` until support lands.
//! * Parameters must bind to identifiers; destructuring patterns are rejected.
//! * `context = true` is unavailable for `&self` methods.
//! * The body of a `context = true` function can't use `?` or `return` directly.
//!   Scope early exits with `async { ... }.await` or `(|| { ... })()`. These can
//!   borrow the context and affect `Send` or reassignment; for more complex
//!   cases, use `RetryableWithContext` by hand.
#![forbid(unsafe_code)]

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::parse::{Parse, ParseStream};
use syn::spanned::Spanned;
use syn::{
    ConstParam, Error, FnArg, GenericParam, Generics, Ident, ImplItemFn, ItemFn, LitBool, Pat,
    Path, Signature, Token, TypeParam, Visibility,
};

// Compiles the README examples as doc tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

/// Attribute for turning a function into a retried one using backon retry APIs.
///
/// For a method taking `&self`, the generated helper method is private to the
/// module where the method is defined:
///
/// ```compile_fail,E0624
/// use backon_macros::backon;
///
/// mod client {
///     use backon_macros::backon;
///
///     pub struct Client;
///
///     impl Client {
///         #[backon]
///         pub fn fetch(&self) -> Result<(), ()> {
///             Ok(())
///         }
///     }
/// }
///
/// fn main() {
///     let client = client::Client;
///     let _ = client.fetch();
///     let _ = client.__backon_fetch_inner();
/// }
/// ```
#[proc_macro_attribute]
pub fn backon(args: TokenStream, input: TokenStream) -> TokenStream {
    match expand_backon(args, input) {
        Ok(tokens) => tokens,
        Err(err) => err.to_compile_error().into(),
    }
}

fn expand_backon(args: TokenStream, input: TokenStream) -> syn::Result<TokenStream> {
    let args = syn::parse2::<BackonArgs>(proc_macro2::TokenStream::from(args))?;
    let input_tokens = proc_macro2::TokenStream::from(input);

    if let Ok(mut item_fn) = syn::parse2::<ItemFn>(input_tokens.clone()) {
        if item_fn.sig.receiver().is_some() {
            let method = syn::parse2::<ImplItemFn>(input_tokens)?;
            return expand_method(&args, method);
        }
        let original_block = (*item_fn.block).clone();
        let body_tokens = quote!(#original_block);
        let block = build_function_body(&args, &item_fn.sig, body_tokens, None, false, false)?;
        *item_fn.block = block;
        return Ok(TokenStream::from(quote!(#item_fn)));
    }

    if let Ok(method) = syn::parse2::<ImplItemFn>(input_tokens) {
        return expand_method(&args, method);
    }

    Err(Error::new(
        proc_macro2::Span::call_site(),
        "#[backon] may only be applied to free functions or inherent methods",
    ))
}

fn expand_method(args: &BackonArgs, method: ImplItemFn) -> syn::Result<TokenStream> {
    let has_receiver = matches!(method.sig.inputs.first(), Some(FnArg::Receiver(_)));

    if !has_receiver {
        let mut wrapper = method;
        wrapper.attrs.retain(|attr| !attr.path().is_ident("backon"));
        let original_block = wrapper.block.clone();
        let body_tokens = quote!(#original_block);
        let block = build_function_body(args, &wrapper.sig, body_tokens, None, false, false)?;
        wrapper.block = block;
        return Ok(TokenStream::from(quote!(#wrapper)));
    }

    let mut helper = method.clone();
    helper.attrs.retain(|attr| !attr.path().is_ident("backon"));
    let helper_ident = format_ident!("__backon_{}_inner", helper.sig.ident);
    helper.sig.ident = helper_ident.clone();
    // Only the wrapper calls the helper, so keep it out of the public API.
    helper.vis = Visibility::Inherited;

    let mut wrapper = method;
    wrapper.attrs.retain(|attr| !attr.path().is_ident("backon"));

    let receiver = match wrapper.sig.inputs.first() {
        Some(FnArg::Receiver(receiver)) => receiver,
        _ => {
            return Err(Error::new(
                wrapper.sig.span(),
                "failed to determine method receiver",
            ));
        }
    };

    if let Some(mutability) = receiver.mutability.as_ref() {
        return Err(Error::new(
            mutability.span(),
            "`#[backon]` does not yet support methods taking `&mut self`; please fall back to manual `RetryableWithContext` usage",
        ));
    }

    if receiver.reference.is_none() {
        return Err(Error::new(
            receiver.self_token.span,
            "`#[backon]` does not support methods that take ownership of `self`; please fall back to manual `RetryableWithContext` usage",
        ));
    }

    if args.context {
        let span = args.context_span.unwrap_or_else(|| receiver.span());
        return Err(Error::new(
            span,
            "`context = true` is not supported for methods taking `&self`",
        ));
    }

    let arg_idents = collect_arg_idents(&wrapper.sig)?;

    let receiver_tokens = quote!(self);
    let helper_args = if arg_idents.is_empty() {
        quote!(#receiver_tokens)
    } else {
        quote!(#receiver_tokens, #(#arg_idents),*)
    };

    let generic_args = helper_generic_args(&wrapper.sig.generics);
    let helper_path = quote!(Self::#helper_ident #generic_args);

    let helper_call = if wrapper.sig.asyncness.is_some() {
        quote!(#helper_path(#helper_args).await)
    } else {
        quote!(#helper_path(#helper_args))
    };

    let body_tokens = quote!({ #helper_call });
    let block = build_function_body(args, &wrapper.sig, body_tokens, None, false, false)?;
    wrapper.block = block;

    Ok(TokenStream::from(quote!(#helper #wrapper)))
}

#[derive(Clone, Default)]
struct BackonArgs {
    backoff: Option<Path>,
    sleep: Option<Path>,
    when: Option<Path>,
    notify: Option<Path>,
    adjust: Option<Path>,
    context: bool,
    context_span: Option<proc_macro2::Span>,
}

impl Parse for BackonArgs {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        if input.is_empty() {
            return Ok(Self::default());
        }

        let mut args = BackonArgs::default();

        while !input.is_empty() {
            let ident: Ident = input.parse()?;
            let key = ident.to_string();
            input.parse::<Token![=]>()?;

            match key.as_str() {
                "backoff" => {
                    ensure_path_unset(args.backoff.is_some(), ident.span())?;
                    args.backoff = Some(input.parse()?);
                }
                "sleep" => {
                    ensure_path_unset(args.sleep.is_some(), ident.span())?;
                    args.sleep = Some(input.parse()?);
                }
                "when" => {
                    ensure_path_unset(args.when.is_some(), ident.span())?;
                    args.when = Some(input.parse()?);
                }
                "notify" => {
                    ensure_path_unset(args.notify.is_some(), ident.span())?;
                    args.notify = Some(input.parse()?);
                }
                "adjust" => {
                    ensure_path_unset(args.adjust.is_some(), ident.span())?;
                    args.adjust = Some(input.parse()?);
                }
                "context" => {
                    if args.context {
                        return Err(Error::new(
                            ident.span(),
                            "`context` cannot be specified more than once",
                        ));
                    }
                    let value: LitBool = input.parse()?;
                    args.context = value.value;
                    args.context_span = Some(value.span());
                }
                other => {
                    return Err(Error::new(
                        ident.span(),
                        format!("unknown parameter `{other}`"),
                    ));
                }
            }

            if input.peek(Token![,]) {
                input.parse::<Token![,]>()?;
            }
        }

        Ok(args)
    }
}

fn ensure_path_unset(already: bool, span: proc_macro2::Span) -> syn::Result<()> {
    if already {
        Err(Error::new(span, "parameter already specified"))
    } else {
        Ok(())
    }
}

/// Returns the generic arguments for the call to the method helper, such as `::<T, { N }>`.
///
/// They can't be inferred when only the body of the method uses them.
fn helper_generic_args(generics: &Generics) -> Option<proc_macro2::TokenStream> {
    let mut args = Vec::new();
    for param in &generics.params {
        let (attrs, arg) = match param {
            GenericParam::Type(TypeParam { attrs, ident, .. }) => (attrs, quote!(#ident)),
            // Without braces, a type with the same name would be used instead.
            GenericParam::Const(ConstParam { attrs, ident, .. }) => (attrs, quote!({ #ident })),
            GenericParam::Lifetime(_) => continue,
        };
        // A `cfg` may remove the parameter, and arguments can't have a `cfg` of their own,
        // so leave all of them to inference.
        if attrs
            .iter()
            .any(|attr| attr.path().is_ident("cfg") || attr.path().is_ident("cfg_attr"))
        {
            return None;
        }
        args.push(arg);
    }
    Some(quote!(::<#(#args),*>))
}

fn collect_arg_idents(sig: &Signature) -> syn::Result<Vec<Ident>> {
    let mut out = Vec::new();
    for input in sig.inputs.iter() {
        if let FnArg::Typed(pat_type) = input {
            match &*pat_type.pat {
                Pat::Ident(pat_ident) => out.push(pat_ident.ident.clone()),
                _ => {
                    return Err(Error::new(
                        pat_type.span(),
                        "parameters must bind to identifiers",
                    ));
                }
            }
        }
    }
    Ok(out)
}

fn build_function_body(
    args: &BackonArgs,
    sig: &Signature,
    body: proc_macro2::TokenStream,
    precomputed_context: Option<ContextInfo>,
    force_context: bool,
    include_receiver: bool,
) -> syn::Result<syn::Block> {
    let is_async = sig.asyncness.is_some();

    let chain_config = ChainConfig {
        is_async,
        backoff: args
            .backoff
            .clone()
            .unwrap_or_else(|| syn::parse_str("::backon::ExponentialBuilder::default").unwrap()),
        sleep: args.sleep.clone(),
        when: args.when.clone(),
        notify: args.notify.clone(),
        adjust: args.adjust.clone(),
    };

    if chain_config.adjust.is_some() && !is_async {
        return Err(Error::new(
            sig.ident.span(),
            "`adjust` is only available for async functions",
        ));
    }

    let context_data = if let Some(context) = precomputed_context {
        Some(context)
    } else if force_context || args.context {
        Some(prepare_context(sig, include_receiver)?)
    } else {
        None
    };

    if chain_config.adjust.is_some() && context_data.is_some() {
        return Err(Error::new(
            sig.ident.span(),
            "`adjust` cannot be combined with `context = true`",
        ));
    }

    let chain_tokens = if let Some(context) = context_data {
        build_with_context_chain(&chain_config, body.clone(), context)
    } else {
        build_simple_chain(&chain_config, body)
    }?;

    syn::parse2(chain_tokens)
}

struct ChainConfig {
    is_async: bool,
    backoff: Path,
    sleep: Option<Path>,
    when: Option<Path>,
    notify: Option<Path>,
    adjust: Option<Path>,
}

#[derive(Clone)]
struct ContextInfo {
    pattern: proc_macro2::TokenStream,
    initial_expr: proc_macro2::TokenStream,
    return_expr: proc_macro2::TokenStream,
    ty: proc_macro2::TokenStream,
}

fn prepare_context(sig: &Signature, include_receiver: bool) -> syn::Result<ContextInfo> {
    let mut patterns = Vec::new();
    let mut exprs = Vec::new();
    let mut return_exprs = Vec::new();
    let mut types = Vec::new();
    for input in sig.inputs.iter() {
        match input {
            FnArg::Receiver(receiver) => {
                if !include_receiver {
                    continue;
                }

                if receiver.reference.is_none() {
                    return Err(Error::new(
                        receiver.self_token.span,
                        "`context = true` does not support methods that take ownership of `self`",
                    ));
                }

                if receiver.colon_token.is_some() {
                    return Err(Error::new(
                        receiver.span(),
                        "`#[backon]` currently supports only `&self` and `&mut self` receivers",
                    ));
                }

                let binding = format_ident!("__backon_self");
                let lifetime = receiver
                    .reference
                    .as_ref()
                    .and_then(|(_, lifetime)| lifetime.as_ref());
                let ty_tokens = if receiver.mutability.is_some() {
                    if let Some(lifetime) = lifetime {
                        quote!(& #lifetime mut Self)
                    } else {
                        quote!(&mut Self)
                    }
                } else if let Some(lifetime) = lifetime {
                    quote!(& #lifetime Self)
                } else {
                    quote!(&Self)
                };

                patterns.push(quote!(#binding));
                exprs.push(quote!(self));
                return_exprs.push(quote!(#binding));
                types.push(ty_tokens);
            }
            FnArg::Typed(pat_type) => match &*pat_type.pat {
                Pat::Ident(pat_ident) => {
                    let ident = &pat_ident.ident;
                    patterns.push(quote!(#pat_ident));
                    exprs.push(quote!(#ident));
                    return_exprs.push(quote!(#ident));
                    let ty = &pat_type.ty;
                    types.push(quote!(#ty));
                }
                _ => {
                    return Err(Error::new(
                        pat_type.pat.span(),
                        "`context = true` requires arguments to bind to identifiers",
                    ));
                }
            },
        }
    }

    let pattern = if patterns.is_empty() {
        quote!(())
    } else {
        quote!((#(#patterns),*))
    };

    let initial_expr = if exprs.is_empty() {
        quote!(())
    } else {
        quote!((#(#exprs),*))
    };

    let return_expr = if return_exprs.is_empty() {
        quote!(())
    } else {
        quote!((#(#return_exprs),*))
    };

    let ty = if types.is_empty() {
        quote!(())
    } else {
        quote!((#(#types),*))
    };

    Ok(ContextInfo {
        pattern,
        initial_expr,
        return_expr,
        ty,
    })
}

fn build_simple_chain(
    config: &ChainConfig,
    body: proc_macro2::TokenStream,
) -> syn::Result<proc_macro2::TokenStream> {
    let backoff_path = &config.backoff;

    let mut chain = if config.is_async {
        quote! {
            (|| async move #body)
                .retry(__backon_builder)
        }
    } else {
        quote! {
            (|| #body)
                .retry(__backon_builder)
        }
    };

    if let Some(path) = config.sleep.clone() {
        chain = quote!(#chain.sleep(#path));
    }

    if let Some(path) = config.when.clone() {
        chain = quote!(#chain.when(#path));
    }

    if let Some(path) = config.notify.clone() {
        chain = quote!(#chain.notify(#path));
    }

    if let Some(path) = config.adjust.clone() {
        chain = quote!(#chain.adjust(#path));
    }

    let executed = if config.is_async {
        quote!(#chain.await)
    } else {
        quote!(#chain.call())
    };

    let trait_use = if config.is_async {
        quote!(
            use ::backon::Retryable as _;
        )
    } else {
        quote!(
            use ::backon::BlockingRetryable as _;
        )
    };

    Ok(quote!({
        #trait_use
        let __backon_builder = (#backoff_path)();
        #executed
    }))
}

fn build_with_context_chain(
    config: &ChainConfig,
    body: proc_macro2::TokenStream,
    context: ContextInfo,
) -> syn::Result<proc_macro2::TokenStream> {
    let backoff_path = &config.backoff;
    let initial_context = &context.initial_expr;
    let return_context = &context.return_expr;
    let context_ty = &context.ty;
    let pattern = &context.pattern;

    // The type goes on the `let`, not on the closure parameter: there, an elided
    // lifetime would be a new one for each call, and the context that is handed
    // back could not have the type of the one that came in.
    let mut chain = if config.is_async {
        quote! {
            (|__backon_ctx| async move {
                let #pattern: #context_ty = __backon_ctx;
                let __backon_result = #body;
                (#return_context, __backon_result)
            })
            .retry(__backon_builder)
        }
    } else {
        quote! {
            (|__backon_ctx| {
                let #pattern: #context_ty = __backon_ctx;
                let __backon_result = #body;
                (#return_context, __backon_result)
            })
            .retry(__backon_builder)
        }
    };

    if let Some(path) = config.sleep.clone() {
        chain = quote!(#chain.sleep(#path));
    }

    if let Some(path) = config.when.clone() {
        chain = quote!(#chain.when(#path));
    }

    if let Some(path) = config.notify.clone() {
        chain = quote!(#chain.notify(#path));
    }

    let trait_use = if config.is_async {
        quote!(
            use ::backon::RetryableWithContext as _;
        )
    } else {
        quote!(
            use ::backon::BlockingRetryableWithContext as _;
        )
    };

    let tail = if config.is_async {
        quote!({
            let (__backon_context, __backon_result) = #chain
                .context(__backon_initial_context)
                .await;
            let _ = __backon_context;
            __backon_result
        })
    } else {
        quote!({
            let (__backon_context, __backon_result) = #chain
                .context(__backon_initial_context)
                .call();
            let _ = __backon_context;
            __backon_result
        })
    };

    Ok(quote!({
        #trait_use
        let __backon_builder = (#backoff_path)();
        let __backon_initial_context: #context_ty = #initial_context;
        #tail
    }))
}
