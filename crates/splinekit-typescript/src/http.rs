use std::collections::BTreeSet;
use std::fmt::Write;

use splinekit_contract::ResourceDescription;
use splinekit_http_contract::{
    application_error_codes, ApplicationDescription, ContractDescription, ErrorResponses,
    HttpMethod, HttpPlan,
};
use splinekit_schema::{Graph, Presence, Shape, StringFormat, UnknownFields};
use std::collections::BTreeMap;

use crate::{contract, render, Artifact, Error, Typescript};

impl Typescript {
    pub fn export_http_client(
        &self,
        contract: &ContractDescription,
        name: &str,
    ) -> Result<Artifact, Error> {
        self.export_http_resources(
            contract.contract().schemas(),
            &[(None, contract.contract().resource())],
            contract.contract().documentation(),
            name,
            contract.plans(),
            contract.problem_types(),
        )
    }

    /// Generate one grouped client sharing a base URL, fetch implementation,
    /// default headers, response policy, and runtime schema table.
    pub fn export_http_application(
        &self,
        application: &ApplicationDescription,
        name: &str,
    ) -> Result<Artifact, Error> {
        self.export_http_resources(
            application.application().schemas(),
            &contract::application_resources(application.application()),
            application.application().documentation(),
            name,
            application.plans(),
            application.problem_types(),
        )
    }

    fn export_http_resources(
        &self,
        schemas: &Graph,
        resources: &[(Option<&str>, &ResourceDescription)],
        documentation: &str,
        name: &str,
        plans: &BTreeMap<String, HttpPlan>,
        problem_types: Option<&str>,
    ) -> Result<Artifact, Error> {
        let void_outputs = plans
            .iter()
            .filter(|(_, plan)| plan.binding.success_status == 204)
            .map(|(id, _)| id.clone())
            .collect();
        let uploads: BTreeMap<String, String> = plans
            .iter()
            .filter_map(|(id, plan)| {
                plan.binding
                    .upload
                    .as_ref()
                    .map(|upload| (id.clone(), upload.argument.clone()))
            })
            .collect();
        let mut artifact = self.export_resources(
            schemas,
            resources,
            documentation,
            name,
            &void_outputs,
            &uploads,
        )?;
        let has_uploads = !uploads.is_empty();
        let occupied: BTreeSet<_> = artifact.symbols.values().cloned().collect();
        for symbol in [
            format!("{name}HttpFailure"),
            format!("{name}HttpErrorContext"),
            format!("{name}HttpOptions"),
            format!("create{name}Client"),
            format!("{name}Client"),
            "__SplinekitWire".into(),
            "__SplinekitPlan".into(),
            "__SplinekitUpload".into(),
            "__SplinekitUploadOptions".into(),
            "__SplinekitXhr".into(),
        ] {
            if occupied.contains(&symbol) {
                return Err(Error::SymbolCollision(symbol));
            }
        }
        let mut definitions = String::from("{\n");
        for (id, definition) in schemas.definitions() {
            writeln!(
                definitions,
                "    [{}]: {},",
                render::string(&id.to_string()),
                wire(&definition.shape)
            )
            .unwrap();
        }
        definitions.push_str("  }");
        let mut methods = String::new();
        for (group, resource) in resources {
            let indent = if group.is_some() { "      " } else { "    " };
            if let Some(group) = group {
                writeln!(
                    methods,
                    "    [{}]: {{",
                    render::string(&crate::names::camel(group))
                )
                .unwrap();
            }
            for operation in resource.operations().values() {
                let plan = plans
                    .get(&operation.id)
                    .ok_or_else(|| Error::MissingHttpBinding(operation.id.clone()))?;
                let method = match plan.binding.method {
                    HttpMethod::Get => "GET",
                    HttpMethod::Post => "POST",
                    HttpMethod::Put => "PUT",
                    HttpMethod::Patch => "PATCH",
                    HttpMethod::Delete => "DELETE",
                };
                let body = plan
                    .binding
                    .body
                    .as_ref()
                    .map(|name| render::string(name))
                    .unwrap_or_else(|| "null".into());
                let paths = plan
                    .path_parameters
                    .iter()
                    .map(|p| render::string(&p.name))
                    .collect::<Vec<_>>()
                    .join(", ");
                let queries = plan
                    .query_parameters
                    .iter()
                    .map(|p| format!("[{}, {}]", render::string(&p.name), p.optional))
                    .collect::<Vec<_>>()
                    .join(", ");
                // The declared application errors the client recognizes:
                // [status (0 = any), codes, wire shape].
                let declared: Vec<(u16, &Shape)> = match &plan.errors {
                    ErrorResponses::Opaque => vec![(0, &operation.error)],
                    ErrorResponses::Declared(responses) => responses
                        .iter()
                        .map(|(status, response)| (*status, &response.error))
                        .collect(),
                };
                let errors = declared
                    .into_iter()
                    .map(|(status, shape)| {
                        let codes = application_error_codes(shape, schemas)
                            .expect("the binding validated the error type")
                            .iter()
                            .map(|code| render::string(code))
                            .collect::<Vec<_>>()
                            .join(", ");
                        format!("[{status}, [{codes}], {}]", wire(shape))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let mut parameters = contract::parameters(operation, &artifact.symbols)?;
                // An upload's file, and its controls, follow the JSON arguments.
                let upload = plan
                    .binding
                    .upload
                    .as_ref()
                    .map(|upload| contract::upload_parameter(operation, &upload.argument));
                if let Some(file) = &upload {
                    parameters = contract::with_upload(parameters, file, name);
                }
                let send = match &upload {
                    Some(file) => format!(", {file}, options"),
                    None => String::new(),
                };
                // Plans say whether their body is a file only in a client
                // that has uploads.
                let upload_plan = match (&plan.binding.upload, has_uploads) {
                    (Some(upload), _) => format!(" upload: {},", upload.max_bytes),
                    (None, true) => " upload: null,".to_owned(),
                    (None, false) => String::new(),
                };
                let fields = operation
                    .arguments
                    .iter()
                    .zip(contract::parameter_names(operation))
                    // Keys are TypeScript property names; encoding maps them to the wire.
                    .map(|(arg, name)| {
                        format!(
                            "[{}]: {}",
                            render::string(&crate::names::camel(&arg.name)),
                            name
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                writeln!(methods, "{indent}[{}]: ({parameters}) => call<{}, {}>({{\n{indent}  method: {method:?}, path: {}, body: {body},{upload_plan} status: {}, paths: [{paths}], queries: [{queries}],\n{indent}  input: {}, output: {}, errors: [{errors}],\n{indent}}}, {{ {fields} }}{send}),",
                render::string(&crate::names::camel(&operation.name)), contract::output(operation, &artifact.symbols, &void_outputs)?, render::shape(&operation.error, &artifact.symbols, 1)?,
                render::string(&plan.binding.path), plan.binding.success_status,
                wire(&operation.input), wire(&operation.output),
            ).unwrap();
            }
            if group.is_some() {
                methods.push_str("    },\n");
            }
        }
        let problem_types = problem_types.map_or_else(|| "null".to_owned(), render::string);
        let template = uploads_only(
            &include_str!("http-runtime.ts")
                .replace("__PREFIX__", name)
                .replace("__PROBLEM_TYPES__", &problem_types),
            has_uploads,
        );
        let (prefix, rest) = template.split_once("/*__DEFINITIONS__*/").unwrap();
        let (middle, suffix) = rest.split_once("/*__METHODS__*/").unwrap();
        let runtime = format!("{prefix}{definitions}{middle}{methods}{suffix}");
        artifact.source.push('\n');
        artifact.source.push_str(&runtime);
        Ok(artifact)
    }
}

/// The runtime with its `// @upload {` sections kept only for a client with
/// uploads, and their `// @upload } else {` alternatives only for one
/// without (the marker lines go either way), so a client without uploads is
/// what it was before they existed.
fn uploads_only(template: &str, has_uploads: bool) -> String {
    #[derive(PartialEq)]
    enum Section {
        Shared,
        Uploads,
        Otherwise,
    }
    let mut kept = String::with_capacity(template.len());
    let mut section = Section::Shared;
    for line in template.split_inclusive('\n') {
        match line.trim() {
            "// @upload {" => section = Section::Uploads,
            "// @upload } else {" => section = Section::Otherwise,
            "// @upload }" => section = Section::Shared,
            _ if section == Section::Uploads && !has_uploads => {}
            _ if section == Section::Otherwise && has_uploads => {}
            _ => kept.push_str(line),
        }
    }
    kept
}

fn wire(shape: &Shape) -> String {
    match shape {
        Shape::Null => "[\"null\"]".into(),
        Shape::String => "[\"string\"]".into(),
        Shape::Formatted(format) => match format {
            StringFormat::Uuid => "[\"string\", \"uuid\"]".into(),
            StringFormat::DateTime => "[\"string\", \"date-time\"]".into(),
            StringFormat::Date => "[\"string\", \"date\"]".into(),
            StringFormat::Uri => "[\"string\", \"uri\"]".into(),
            StringFormat::Decimal => "[\"string\", \"decimal\"]".into(),
            StringFormat::Integer { signed, bits } => {
                format!("[\"string\", \"integer\", {signed}, {bits}]")
            }
        },
        Shape::Number { bits } => format!("[\"number\", {bits}]"),
        // Any string: unknown values pass through to the caller.
        Shape::Open(_) => "[\"string\"]".into(),
        Shape::Boolean => "[\"boolean\"]".into(),
        Shape::Integer { signed, bits } => format!("[\"integer\", {signed}, {bits}]"),
        Shape::Literal(value) => format!("[\"literal\", {}]", render::string(value)),
        Shape::Ref(id) => format!("[\"ref\", {}]", render::string(&id.to_string())),
        Shape::Array(value) => format!("[\"array\", {}]", wire(value)),
        Shape::Map(value) => format!("[\"map\", {}]", wire(value)),
        Shape::Tuple(values) | Shape::Union(values) => {
            let kind = if matches!(shape, Shape::Tuple(_)) {
                "tuple"
            } else {
                "union"
            };
            let values = values.iter().map(wire).collect::<Vec<_>>().join(", ");
            format!("[{kind:?}, [{values}]]")
        }
        Shape::Object(object) => {
            let fields = object
                .fields
                .iter()
                .map(|f| {
                    format!(
                        "[{}, {}, {}, {}]",
                        render::string(&f.name),
                        render::string(&crate::names::field(f)),
                        wire(&f.shape),
                        f.presence == Presence::Optional
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "[\"object\", {}, [{fields}]]",
                object.unknown_fields == UnknownFields::Ignore
            )
        }
    }
}
