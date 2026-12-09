use serde_json::{json, Map, Value};
use splinekit_contract::Operation;
use splinekit_http_contract::{
    application_error_schema, ErrorResponses, HttpMethod, HttpPlan, PROBLEM_CONTENT_TYPE,
};

use crate::{schema::Schemas, Result};

pub(crate) const FRAMEWORK_SCHEMA: &str = "ServiceError";
fn framework_ref() -> Value {
    json!({"$ref":format!("#/components/schemas/{FRAMEWORK_SCHEMA}")})
}

pub(crate) fn framework_response() -> Value {
    error_response("Request or service failure.", framework_ref())
}

pub(crate) fn method(method: HttpMethod) -> &'static str {
    match method {
        HttpMethod::Get => "get",
        HttpMethod::Post => "post",
        HttpMethod::Put => "put",
        HttpMethod::Patch => "patch",
        HttpMethod::Delete => "delete",
    }
}

pub(crate) fn render(
    op: &Operation,
    plan: &HttpPlan,
    group: &str,
    schemas: &Schemas<'_>,
) -> Result<Value> {
    let mut operation = json!({"operationId":op.id,"tags":[group]});
    if let Some(summary) = op
        .documentation
        .lines()
        .next()
        .filter(|line| !line.trim().is_empty())
    {
        operation["summary"] = summary.into();
    }
    let wire = match &plan.binding.upload {
        Some(upload) => format!(
            "Query parameters use URL form encoding. Duplicate or unknown query parameters are rejected. The request body is one file's bytes, at most {} bytes: a larger declared Content-Length is refused before the body is read.",
            upload.max_bytes
        ),
        None => format!(
            "Query parameters use URL form encoding. Duplicate or unknown query parameters are rejected. Request bodies are limited to {} bytes.",
            plan.binding.body_limit()
        ),
    };
    operation["description"] = if op.documentation.is_empty() {
        wire
    } else {
        format!("{}\n\n{wire}", op.documentation)
    }
    .into();
    let mut parameters = Vec::new();
    for (location, values) in [
        ("path", &plan.path_parameters),
        ("query", &plan.query_parameters),
    ] {
        for parameter in values {
            let argument = op
                .arguments
                .iter()
                .find(|a| a.name == parameter.name)
                .expect("validated HTTP argument");
            let schema = if location == "query" && parameter.optional {
                schemas
                    .present(&argument.shape)?
                    .expect("validated scalar query")
            } else {
                schemas.render(&argument.shape)?
            };
            let mut value = json!({"name":parameter.name,"in":location,"required":location=="path"||!parameter.optional,
                "schema":schema,"style":if location=="path"{"simple"}else{"form"},"explode":location=="query"});
            let mut docs = schemas.argument_documentation(op, &parameter.name);
            if location == "query" && parameter.optional {
                if !docs.is_empty() {
                    docs.push_str("\n\n");
                }
                docs.push_str("Omit this optional parameter when no value is supplied.");
            }
            if !docs.is_empty() {
                value["description"] = docs.into();
            }
            parameters.push(value);
        }
    }
    if !parameters.is_empty() {
        operation["parameters"] = json!(parameters);
    }
    if let Some(body) = &plan.binding.body {
        let argument = op
            .arguments
            .iter()
            .find(|a| &a.name == body)
            .expect("validated body argument");
        let mut description = schemas.argument_documentation(op, body);
        if !description.is_empty() {
            description.push_str("\n\n");
        }
        description.push_str("A JSON body is required, even when its value may be null. application/json and application subtypes ending in +json are accepted, including content-type parameters.");
        operation["requestBody"] = json!({"required":true,"description":description,
            "content":{"application/json":{"schema":schemas.render(&argument.shape)?}}});
    }
    if let Some(upload) = &plan.binding.upload {
        // Raw bytes, in OpenAPI 3.1: a media type with no schema (a schema
        // would describe a JSON value).
        let binary = json!({});
        let content: Map<String, Value> = if upload.accept.is_empty() {
            [("application/octet-stream".to_owned(), binary)]
                .into_iter()
                .collect()
        } else {
            upload
                .accept
                .iter()
                .map(|range| (range.clone(), binary.clone()))
                .collect()
        };
        let description = if upload.accept.is_empty() {
            format!(
                "The file's bytes (any media type), at most {} bytes.",
                upload.max_bytes
            )
        } else {
            format!(
                "The file's bytes, at most {} bytes, with its Content-Type one of {}.",
                upload.max_bytes,
                upload.accept.join(", ")
            )
        };
        operation["requestBody"] =
            json!({"required":true,"description":description,"content":content});
    }
    let mut responses = Map::new();
    let success = if plan.binding.success_status == 204 {
        json!({"description":"Success with no response body."})
    } else {
        json!({"description":"Success.","content":{"application/json":{"schema":schemas.render(&op.output)?}}})
    };
    responses.insert(plan.binding.success_status.to_string(), success);
    let fallback = match &plan.errors {
        ErrorResponses::Opaque => {
            let application = application_error_schema(&op.error, schemas.graph)
                .map_err(|error| crate::Error::Configuration(error.to_string()))?;
            error_response(
                "Application error or request/service failure. Branch on the problem's `code`.",
                json!({"anyOf":[schemas.render(&application)?,framework_ref()]}),
            )
        }
        ErrorResponses::Declared(_) => {
            json!({"$ref":"#/components/responses/ServiceErrorResponse"})
        }
    };
    // A JSON body takes one type; an upload refuses a content coding (and
    // types outside `accept`).
    let restricted_types = plan.binding.body.is_some() || plan.binding.upload.is_some();
    for status in [400, 413, 500]
        .into_iter()
        .chain(restricted_types.then_some(415))
    {
        responses.insert(status.to_string(), fallback.clone());
    }
    responses.insert("4XX".into(), fallback.clone());
    responses.insert("5XX".into(), fallback);
    if let ErrorResponses::Declared(declared) = &plan.errors {
        for (status, response) in declared {
            responses.insert(
                status.to_string(),
                error_response(
                    "Application error or request/service failure. Branch on the problem's `code`.",
                    json!({"anyOf":[schemas.render(&response.body)?,framework_ref()]}),
                ),
            );
        }
    }
    operation["responses"] = Value::Object(responses);
    Ok(operation)
}

fn error_response(description: &str, body: Value) -> Value {
    json!({"description":description,"content":{PROBLEM_CONTENT_TYPE:{"schema":body}}})
}
