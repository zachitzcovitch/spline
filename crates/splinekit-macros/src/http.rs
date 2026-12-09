use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Verb {
    fn parse(path: &syn::Path) -> Option<Self> {
        if path.is_ident("get") {
            Some(Self::Get)
        } else if path.is_ident("post") {
            Some(Self::Post)
        } else if path.is_ident("put") {
            Some(Self::Put)
        } else if path.is_ident("patch") {
            Some(Self::Patch)
        } else if path.is_ident("delete") {
            Some(Self::Delete)
        } else {
            None
        }
    }
}

pub struct Binding {
    pub verb: Verb,
    pub path: syn::LitStr,
    pub body: Option<syn::LitStr>,
    pub status: u16,
    /// `body_limit = <usize expression>`: the most body bytes the server reads.
    pub body_limit: Option<syn::Expr>,
    /// `upload = "<argument>"`: that argument's bytes are the whole body.
    pub upload: Option<syn::LitStr>,
    /// `max_bytes = <u64 expression>`: the most bytes of an upload.
    pub max_bytes: Option<syn::Expr>,
    /// `accept = ["type/subtype", …]`: the media types an upload takes.
    pub accept: Vec<syn::LitStr>,
}

/// Whether `range` is `type/subtype` or `type/*` in lowercase tokens (as the
/// binding checks it).
fn media_range(range: &str) -> bool {
    let token = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "!#$&-^_.+".contains(c))
    };
    match range.split_once('/') {
        Some((kind, subtype)) => token(kind) && (subtype == "*" || token(subtype)),
        None => false,
    }
}

/// The contract-level HTTP option: `#[http(problem_types = "https://…/errors")]`
/// on the trait, where the contract's RFC 9457 problem types live.
pub fn take_contract(attributes: &mut Vec<syn::Attribute>) -> syn::Result<Option<syn::LitStr>> {
    let mut problem_types = None;
    let mut retained = Vec::new();
    for attribute in attributes.drain(..) {
        if !attribute.path().is_ident("http") {
            retained.push(attribute);
            continue;
        }
        attribute.parse_nested_meta(|meta| {
            if !meta.path.is_ident("problem_types") {
                return Err(meta.error("the supported contract HTTP option is problem_types"));
            }
            let base: syn::LitStr = meta.value()?.parse()?;
            let value = base.value();
            let scheme = value.split_once(':').map(|(scheme, _)| scheme);
            if !scheme.is_some_and(|scheme| {
                scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                    && scheme
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            }) || value.ends_with('/')
                || value.contains(|c: char| c.is_whitespace() || matches!(c, '?' | '#'))
            {
                return Err(syn::Error::new_spanned(
                    &base,
                    "problem_types must be an absolute URI without a query, fragment or trailing slash",
                ));
            }
            if problem_types.replace(base).is_some() {
                return Err(meta.error("duplicate problem_types"));
            }
            Ok(())
        })?;
    }
    *attributes = retained;
    Ok(problem_types)
}

pub fn take(attributes: &mut Vec<syn::Attribute>) -> syn::Result<Option<Binding>> {
    let mut binding = None;
    let mut retained = Vec::new();
    for attribute in attributes.drain(..) {
        if !attribute.path().is_ident("http") {
            retained.push(attribute);
            continue;
        }
        if binding.is_some() {
            return Err(syn::Error::new_spanned(attribute, "duplicate HTTP binding"));
        }
        let mut route = None;
        let mut body = None;
        let mut status = None;
        let mut body_limit = None;
        let mut upload = None;
        let mut max_bytes = None;
        let mut accept = None;
        attribute.parse_nested_meta(|meta| {
            if let Some(verb) = Verb::parse(&meta.path) {
                let path: syn::LitStr = meta.value()?.parse()?;
                if route.replace((verb, path)).is_some() {
                    return Err(meta.error("expected one HTTP method/path"));
                }
            } else if meta.path.is_ident("body") {
                if body
                    .replace(meta.value()?.parse::<syn::LitStr>()?)
                    .is_some()
                {
                    return Err(meta.error("duplicate HTTP body mapping"));
                }
            } else if meta.path.is_ident("status") {
                let value: syn::LitInt = meta.value()?.parse()?;
                if status.replace(value.base10_parse::<u16>()?).is_some() {
                    return Err(meta.error("duplicate success status"));
                }
            } else if meta.path.is_ident("body_limit") {
                if body_limit
                    .replace(meta.value()?.parse::<syn::Expr>()?)
                    .is_some()
                {
                    return Err(meta.error("duplicate body_limit"));
                }
            } else if meta.path.is_ident("upload") {
                if upload
                    .replace(meta.value()?.parse::<syn::LitStr>()?)
                    .is_some()
                {
                    return Err(meta.error("duplicate upload"));
                }
            } else if meta.path.is_ident("max_bytes") {
                if max_bytes
                    .replace(meta.value()?.parse::<syn::Expr>()?)
                    .is_some()
                {
                    return Err(meta.error("duplicate max_bytes"));
                }
            } else if meta.path.is_ident("accept") {
                let list: syn::ExprArray = meta.value()?.parse()?;
                let mut ranges = Vec::new();
                for element in list.elems {
                    let syn::Expr::Lit(syn::ExprLit {
                        lit: syn::Lit::Str(range),
                        ..
                    }) = element
                    else {
                        return Err(syn::Error::new_spanned(
                            element,
                            "accept takes string media types",
                        ));
                    };
                    if !media_range(&range.value()) {
                        return Err(syn::Error::new_spanned(
                            &range,
                            "accept takes type/subtype or type/* media types, in lowercase",
                        ));
                    }
                    ranges.push(range);
                }
                if accept.replace(ranges).is_some() {
                    return Err(meta.error("duplicate accept"));
                }
            } else {
                return Err(meta.error(
                    "supported HTTP options are get, post, put, patch, delete, body, status, body_limit, upload, max_bytes, and accept",
                ));
            }
            Ok(())
        })?;
        let (verb, path) = route.ok_or_else(|| {
            syn::Error::new_spanned(
                &attribute,
                "HTTP binding requires get, post, put, patch, or delete",
            )
        })?;
        let status = status.unwrap_or(200);
        if !matches!(status, 200 | 201 | 204) {
            return Err(syn::Error::new_spanned(
                &attribute,
                "supported success statuses are 200, 201, and 204",
            ));
        }
        if verb == Verb::Get && body.is_some() {
            return Err(syn::Error::new_spanned(
                &attribute,
                "GET cannot have a JSON body mapping",
            ));
        }
        if verb == Verb::Delete && body.is_some() {
            return Err(syn::Error::new_spanned(
                &attribute,
                "DELETE cannot have a JSON body mapping in this profile",
            ));
        }
        if let Some(upload) = &upload {
            if matches!(verb, Verb::Get | Verb::Delete) {
                return Err(syn::Error::new_spanned(
                    upload,
                    "an upload is sent with POST, PUT or PATCH",
                ));
            }
            if body.is_some() || body_limit.is_some() {
                return Err(syn::Error::new_spanned(
                    upload,
                    "an upload's body is its file: no JSON body mapping or body_limit (use max_bytes)",
                ));
            }
            let Some(limit) = &max_bytes else {
                return Err(syn::Error::new_spanned(
                    upload,
                    "an upload needs max_bytes: the most bytes the server reads",
                ));
            };
            if let syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Int(value),
                ..
            }) = limit
            {
                if value.base10_parse::<u64>().ok() == Some(0) {
                    return Err(syn::Error::new_spanned(
                        limit,
                        "max_bytes must be at least one byte",
                    ));
                }
            }
        } else if let Some(limit) = &max_bytes {
            return Err(syn::Error::new_spanned(
                limit,
                "max_bytes and accept are for an upload: name it with upload = \"…\"",
            ));
        } else if let Some(range) = accept.as_ref().and_then(|ranges| ranges.first()) {
            return Err(syn::Error::new_spanned(
                range,
                "max_bytes and accept are for an upload: name it with upload = \"…\"",
            ));
        }
        if matches!(verb, Verb::Put | Verb::Patch) && body.is_none() && upload.is_none() {
            return Err(syn::Error::new_spanned(
                &attribute,
                "PUT and PATCH require a JSON body mapping or an upload",
            ));
        }
        if let Some(limit) = &body_limit {
            if body.is_none() {
                return Err(syn::Error::new_spanned(
                    limit,
                    "body_limit needs a JSON body mapping",
                ));
            }
            // A literal zero is caught here; any other expression is checked
            // when the contract is described.
            if let syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Int(value),
                ..
            }) = limit
            {
                if value.base10_parse::<u64>().ok() == Some(0) {
                    return Err(syn::Error::new_spanned(
                        limit,
                        "body_limit must be at least one byte",
                    ));
                }
            }
        }
        binding = Some(Binding {
            verb,
            path,
            body,
            status,
            body_limit,
            upload,
            max_bytes,
            accept: accept.unwrap_or_default(),
        });
    }
    *attributes = retained;
    Ok(binding)
}

impl Binding {
    pub fn validate(&self, query: bool, fields: &[syn::Ident]) -> syn::Result<()> {
        if self.verb == Verb::Get && !query {
            return Err(syn::Error::new_spanned(
                &self.path,
                "mutations cannot be bound to GET",
            ));
        }
        if query && matches!(self.verb, Verb::Put | Verb::Patch | Verb::Delete) {
            return Err(syn::Error::new_spanned(
                &self.path,
                "PUT, PATCH, and DELETE must be mutations",
            ));
        }
        let names: Vec<_> = fields
            .iter()
            .map(|f| f.to_string().trim_start_matches("r#").to_owned())
            .collect();
        let mut mapped = std::collections::BTreeSet::new();
        let path = self.path.value();
        if !path.starts_with('/') {
            return Err(syn::Error::new_spanned(
                &self.path,
                "HTTP path must start with /",
            ));
        }
        for segment in path.split('/').skip(1) {
            if let Some(name) = segment.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                if !names.iter().any(|n| n == name) || !mapped.insert(name.to_owned()) {
                    return Err(syn::Error::new_spanned(
                        &self.path,
                        "path placeholder must name a distinct operation argument",
                    ));
                }
            }
        }
        if let Some(body) = &self.body {
            if !names.contains(&body.value()) || mapped.contains(&body.value()) {
                return Err(syn::Error::new_spanned(
                    body,
                    "body must name an argument not already in the path",
                ));
            }
        }
        if let Some(upload) = &self.upload {
            if names.last() != Some(&upload.value()) {
                return Err(syn::Error::new_spanned(
                    upload,
                    "upload must name the operation's last argument (a splinekit::Upload)",
                ));
            }
            if mapped.contains(&upload.value()) {
                return Err(syn::Error::new_spanned(
                    upload,
                    "the upload argument can't be in the path",
                ));
            }
        }
        Ok(())
    }

    /// The upload argument's name, when the operation takes one.
    pub fn upload_argument(&self) -> Option<String> {
        self.upload.as_ref().map(syn::LitStr::value)
    }

    pub fn metadata(&self, runtime: &syn::Path) -> TokenStream {
        let method = match self.verb {
            Verb::Get => quote!(#runtime::http::contract::HttpMethod::Get),
            Verb::Post => quote!(#runtime::http::contract::HttpMethod::Post),
            Verb::Put => quote!(#runtime::http::contract::HttpMethod::Put),
            Verb::Patch => quote!(#runtime::http::contract::HttpMethod::Patch),
            Verb::Delete => quote!(#runtime::http::contract::HttpMethod::Delete),
        };
        let path = &self.path;
        let body = match &self.body {
            Some(body) => quote!(::core::option::Option::Some(::std::string::String::from(#body))),
            None => quote!(::core::option::Option::None),
        };
        let status = self.status;
        let body_limit = match &self.body_limit {
            Some(limit) => {
                quote_spanned!(syn::spanned::Spanned::span(limit)=> ::core::option::Option::Some::<usize>(#limit))
            }
            None => quote!(::core::option::Option::None),
        };
        let upload = match (&self.upload, &self.max_bytes) {
            (Some(argument), Some(limit)) => {
                let accept = &self.accept;
                let limit = quote_spanned!(syn::spanned::Spanned::span(limit)=> #limit);
                quote!(::core::option::Option::Some(#runtime::http::contract::UploadBinding {
                    argument: ::std::string::String::from(#argument),
                    max_bytes: #limit,
                    accept: ::std::vec![#(::std::string::String::from(#accept)),*],
                }))
            }
            _ => quote!(::core::option::Option::None),
        };
        quote!(#runtime::http::contract::HttpBinding {
            method: #method, path: ::std::string::String::from(#path), body: #body, success_status: #status,
            body_limit: #body_limit, upload: #upload,
        })
    }
}

pub struct Method {
    pub name: syn::Ident,
    pub wire_name: syn::LitStr,
    pub fields: Vec<syn::Ident>,
    pub types: Vec<syn::Ident>,
    pub output: syn::Ident,
    pub output_span: proc_macro2::Span,
    pub error: syn::Ident,
    pub binding: Binding,
}

pub fn generate(
    methods: &[Method],
    runtime: &syn::Path,
    trait_name: &syn::Ident,
    namespace: Option<&syn::LitStr>,
    problem_types: Option<&syn::LitStr>,
) -> syn::Result<TokenStream> {
    let problem_types = match problem_types {
        Some(base) => quote!(::core::option::Option::Some(#base)),
        None => quote!(::core::option::Option::None),
    };
    let mut client_methods = Vec::new();
    let mut verify = Vec::new();
    let mut routes = Vec::new();
    let mut policies = Vec::new();
    let mut bindings = Vec::new();
    let mut error_mappings = Vec::new();
    let mut no_content = Vec::new();
    let mut operation_routers = Vec::new();
    for method in methods {
        let name = &method.name;
        if [
            "new",
            "with_http",
            "with_transport",
            "with_response_policy",
            "__from_inner",
            "Client",
            "__Service",
            "__ErrorPolicy",
        ]
        .contains(&name.to_string().as_str())
        {
            return Err(syn::Error::new_spanned(
                name,
                "operation name conflicts with the HTTP client API",
            ));
        }
        let fields = &method.fields;
        let types = &method.types;
        let output = &method.output;
        let error = &method.error;
        let wire_name = &method.wire_name;
        let id = if let Some(namespace) = namespace {
            let id = format!("{}.{}", namespace.value(), wire_name.value());
            quote!(#id)
        } else {
            quote!(&::std::format!("{}.{}", super::__splinekit_namespace(), #wire_name))
        };
        let metadata = method.binding.metadata(runtime);
        bindings.push(quote! { ( <super::#name::Operation as #runtime::runtime::Operation>::id(), #metadata ) });
        error_mappings.push(quote! {
            (
                <super::#name::Operation as #runtime::runtime::Operation>::id(),
                <P as #runtime::http::ErrorPolicy<super::super::#error>>::mapping(errors),
            )
        });
        if method.binding.status == 204 {
            no_content.push(quote_spanned! {method.output_span=> #runtime::__private::assert_no_content::<super::super::#output>(); });
        }
        verify.push(quote! {
            #runtime::http::verify_serde::<super::#name::Input>()?;
            #runtime::http::verify_serde::<super::super::#output>()?;
            #runtime::http::verify_serde::<super::super::#error>()?;
        });
        // An upload's argument: sent as the body, set on the input after the
        // rest is decoded.
        let upload = method.binding.upload_argument().map(|argument| {
            fields
                .iter()
                .find(|field| field.to_string().trim_start_matches("r#") == argument)
                .expect("validated upload argument")
                .clone()
        });
        client_methods.push(match &upload {
            Some(file) => quote! {
                pub async fn #name(&self, #(#fields: super::super::#types),*)
                    -> ::core::result::Result<super::super::#output, #runtime::http::CallError<super::super::#error>>
                {
                    let mut input = super::#name::Input { #(#fields),* };
                    let upload = ::core::mem::take(&mut input.#file);
                    self.inner.call_upload(#id, input, upload).await
                }
            },
            None => quote! {
                pub async fn #name(&self, #(#fields: super::super::#types),*)
                    -> ::core::result::Result<super::super::#output, #runtime::http::CallError<super::super::#error>>
                {
                    self.inner.call(#id, super::#name::Input { #(#fields),* }).await
                }
            },
        });
        // Decode the request into the input (the upload's body into its
        // argument), invoke, and respond; an upload that went over its limit
        // while read answers 413 whatever the handler made of it.
        let handle = |input: TokenStream,
                      problem_types: TokenStream,
                      request: TokenStream,
                      service: TokenStream| match &upload {
            Some(file) => quote! {
                let (mut __splinekit_input, __splinekit_upload, __splinekit_limit) =
                    match #runtime::http::server::decode_upload::<#input>(#request, &plan).await {
                        Ok(decoded) => decoded,
                        Err(error) => return #runtime::http::server::fault_response(error, #problem_types),
                    };
                __splinekit_input.#file = __splinekit_upload;
                let result = #runtime::runtime::invoke(#service, __splinekit_input).await;
                __splinekit_limit.respond(
                    #runtime::http::server::respond_call(result, plan.binding.success_status, &*errors, #problem_types),
                    #problem_types,
                )
            },
            None => quote! {
                let __splinekit_input = match #runtime::http::server::decode::<#input>(#request, &plan).await {
                    Ok(input) => input,
                    Err(error) => return #runtime::http::server::fault_response(error, #problem_types),
                };
                let result = #runtime::runtime::invoke(#service, __splinekit_input).await;
                #runtime::http::server::respond_call(result, plan.binding.success_status, &*errors, #problem_types)
            },
        };
        let shared_route = handle(
            quote!(super::#name::Input),
            quote!(__PROBLEM_TYPES),
            quote!(__splinekit_request),
            quote!(super::#name::Service::new(service)),
        );
        let operation_route = handle(
            quote!(super::super::#name::Input),
            quote!(super::__PROBLEM_TYPES),
            quote!(request),
            quote!(service),
        );
        policies.push(quote!(#runtime::http::ErrorPolicy<super::super::#error>));
        let route_method = match method.binding.verb {
            Verb::Get => quote!(#runtime::http::axum::routing::get),
            Verb::Post => quote!(#runtime::http::axum::routing::post),
            Verb::Put => quote!(#runtime::http::axum::routing::put),
            Verb::Patch => quote!(#runtime::http::axum::routing::patch),
            Verb::Delete => quote!(#runtime::http::axum::routing::delete),
        };
        routes.push(quote! {
            let __splinekit_id = <super::#name::Operation as #runtime::runtime::Operation>::id();
            let __splinekit_plan = ::std::sync::Arc::new(
                __splinekit_description.plans()[&__splinekit_id].clone()
            );
            let __splinekit_path = __splinekit_plan.binding.path.clone();
            let __splinekit_route_factory = ::std::sync::Arc::clone(&__splinekit_factory);
            let __splinekit_route_errors = ::std::sync::Arc::clone(&__splinekit_errors);
            __splinekit_router = __splinekit_router.route(&__splinekit_path, #route_method(
                move |__splinekit_request: #runtime::http::axum::extract::Request| {
                    let factory = ::std::sync::Arc::clone(&__splinekit_route_factory);
                    let errors = ::std::sync::Arc::clone(&__splinekit_route_errors);
                    let plan = ::std::sync::Arc::clone(&__splinekit_plan);
                    async move {
                        let context = #runtime::http::RequestContext::from_request(&__splinekit_request);
                        let service = match factory(context).await {
                            Ok(service) => service,
                            Err(error) => return #runtime::http::server::fault_response(error, __PROBLEM_TYPES),
                        };
                        #shared_route
                    }
                }
            ));
        });
        operation_routers.push(quote! {
            /// Bind a configured typed Tower service to this operation's HTTP route.
            pub mod #name {
                use super::__splinekit_runtime;
                pub fn router<S, P>(service: S, errors: P) -> ::core::result::Result<#runtime::http::axum::Router, #runtime::http::BuildError>
                where
                    S: #runtime::runtime::tower::Service<super::super::#name::Input,
                        Response = ::core::result::Result<super::super::super::#output, super::super::super::#error>>
                        + Clone + Send + Sync + 'static,
                    S::Future: Send,
                    S::Error: Into<#runtime::runtime::BoxError>,
                    P: #runtime::http::ErrorPolicy<super::super::super::#error>,
                {
                    let mut description = super::describe()?;
                    let id = <super::super::#name::Operation as #runtime::runtime::Operation>::id();
                    description.errors(&id, <P as #runtime::http::ErrorPolicy<super::super::super::#error>>::mapping(&errors))?;
                    let plan = ::std::sync::Arc::new(description.plans()[&id].clone());
                    let path = plan.binding.path.clone();
                    let service = ::std::sync::Arc::new(service);
                    let errors = ::std::sync::Arc::new(errors);
                    Ok(#runtime::http::axum::Router::new().route(&path, #route_method(
                        move |request: #runtime::http::axum::extract::Request| {
                            let service = (*service).clone();
                            let plan = ::std::sync::Arc::clone(&plan);
                            let errors = ::std::sync::Arc::clone(&errors);
                            async move {
                                #operation_route
                            }
                        }
                    )))
                }
            }
        });
    }
    Ok(quote! {
        use super::__splinekit_runtime;

        #runtime::__private::http_server! {
        impl<S, P> #runtime::http::HttpServiceBinding<S, P> for super::Definition
        where S: super::super::#trait_name + 'static, P: __ErrorPolicy {
            fn router_shared(service: ::std::sync::Arc<S>, errors: P)
                -> ::core::result::Result<#runtime::http::axum::Router, #runtime::http::BuildError>
            {
                router_with(move |_| {
                    let service = ::std::sync::Arc::clone(&service);
                    async move { Ok(service) }
                }, errors)
            }
        }
        impl<S, P> #runtime::http::HttpFactoryBinding<S, P> for super::Definition
        where S: super::super::#trait_name + 'static, P: __ErrorPolicy {
            fn router_with<F, Fut>(factory: F, errors: P)
                -> ::core::result::Result<#runtime::http::axum::Router, #runtime::http::BuildError>
            where
                F: Fn(#runtime::http::RequestContext) -> Fut + Send + Sync + 'static,
                Fut: ::core::future::Future<Output = ::core::result::Result<::std::sync::Arc<S>, #runtime::http::Fault>> + Send + 'static,
            {
                router_with(factory, errors)
            }
        }
        }

        /// Where this contract's RFC 9457 problem types live, when it declares them.
        #[doc(hidden)]
        pub const __PROBLEM_TYPES: ::core::option::Option<&str> = #problem_types;

        /// Select and validate this contract's HTTP binding.
        pub fn describe() -> ::core::result::Result<#runtime::http::contract::ContractDescription, #runtime::http::BuildError> {
            #(#no_content)*
            let mut builder = #runtime::http::contract::ContractBuilder::new(super::describe()?);
            for (id, binding) in __bindings() { builder.bind(&id, binding)?; }
            if let ::core::option::Option::Some(base) = __PROBLEM_TYPES { builder.problem_types(base)?; }
            Ok(builder.finish()?)
        }
        /// Describe the binding with the selected policy's application-error responses.
        pub fn describe_with<P: __ErrorPolicy>(errors: &P)
            -> ::core::result::Result<#runtime::http::contract::ContractDescription, #runtime::http::BuildError>
        {
            let mut description = describe()?;
            for (id, mapping) in __error_mappings(errors) { description.errors(&id, mapping)?; }
            Ok(description)
        }
        #[doc(hidden)]
        pub fn __error_mappings<P: __ErrorPolicy>(errors: &P)
            -> ::std::vec::Vec<(::std::string::String, #runtime::http::contract::ErrorMapping)>
        {
            ::std::vec![#(#error_mappings),*]
        }
        #[doc(hidden)]
        pub fn __bindings() -> ::std::vec::Vec<(::std::string::String, #runtime::http::contract::HttpBinding)> {
            #(#no_content)*
            ::std::vec![#(#bindings),*]
        }

        #runtime::__private::http_client! {
        #[derive(Clone, Debug)]
        pub struct Client { inner: #runtime::http::Client }

        impl Client {
            pub fn new(base_url: &str) -> ::core::result::Result<Self, #runtime::http::BuildError> {
                Self::__from_inner(#runtime::http::Client::new(base_url, &describe()?)?)
            }
            pub fn with_http(base_url: &str, client: #runtime::http::reqwest::Client)
                -> ::core::result::Result<Self, #runtime::http::BuildError>
            {
                Self::__from_inner(#runtime::http::Client::with_http(base_url, &describe()?, client)?)
            }
            /// Send through a Tower transport, such as `ReqwestTransport` wrapped in
            /// authentication, retry or timeout layers.
            pub fn with_transport<T: #runtime::http::Transport>(base_url: &str, transport: T)
                -> ::core::result::Result<Self, #runtime::http::BuildError>
            {
                Self::__from_inner(#runtime::http::Client::with_transport(base_url, &describe()?, transport)?)
            }
            #[doc(hidden)]
            pub fn __from_inner(inner: #runtime::http::Client) -> ::core::result::Result<Self, #runtime::http::BuildError> {
                #(#verify)*
                Ok(Self { inner })
            }
            pub fn with_response_policy(mut self, policy: #runtime::http::ResponsePolicy) -> Self {
                self.inner = self.inner.with_response_policy(policy);
                self
            }
            #(#client_methods)*
        }
        }

        #[doc(hidden)]
        pub trait __ErrorPolicy: Send + Sync + 'static #(+ #policies)* {}
        impl<P: Send + Sync + 'static #(+ #policies)*> __ErrorPolicy for P {}

        #runtime::__private::http_server! {
        pub fn router<S, P>(service: S, errors: P)
            -> ::core::result::Result<#runtime::http::axum::Router, #runtime::http::BuildError>
        where S: super::super::#trait_name + 'static, P: __ErrorPolicy {
            let service = ::std::sync::Arc::new(service);
            router_with(move |_| {
                let service = ::std::sync::Arc::clone(&service);
                async move { Ok(service) }
            }, errors)
        }

        pub fn router_with<S, P, F, Fut>(factory: F, errors: P)
            -> ::core::result::Result<#runtime::http::axum::Router, #runtime::http::BuildError>
        where
            S: super::super::#trait_name + 'static,
            P: __ErrorPolicy,
            F: ::core::ops::Fn(#runtime::http::RequestContext) -> Fut + ::core::marker::Send + ::core::marker::Sync + 'static,
            Fut: ::core::future::Future<Output = ::core::result::Result<::std::sync::Arc<S>, #runtime::http::Fault>> + ::core::marker::Send + 'static,
        {
            __router_with(::std::sync::Arc::new(factory), ::std::sync::Arc::new(errors))
        }

        #[doc(hidden)]
        pub fn __router_with<S, P, F, Fut>(
            __splinekit_factory: ::std::sync::Arc<F>, __splinekit_errors: ::std::sync::Arc<P>,
        ) -> ::core::result::Result<#runtime::http::axum::Router, #runtime::http::BuildError>
        where
            S: super::super::#trait_name + 'static,
            P: __ErrorPolicy,
            F: ::core::ops::Fn(#runtime::http::RequestContext) -> Fut + ::core::marker::Send + ::core::marker::Sync + 'static,
            Fut: ::core::future::Future<Output = ::core::result::Result<::std::sync::Arc<S>, #runtime::http::Fault>> + ::core::marker::Send + 'static,
        {
            let __splinekit_description = describe_with(&*__splinekit_errors)?;
            #[allow(unused_mut)]
            let mut __splinekit_router = #runtime::http::axum::Router::new();
            #(#routes)*
            Ok(__splinekit_router)
        }
        #(#operation_routers)*
        }
    })
}
