export type __PREFIX__HttpFailure =
  | { kind: "transport" | "encode"; message: string }
  /** A response the client can't read as the contract says, with its headers. */
  | { kind: "protocol"; message: string; headers: globalThis.Headers }
  | { kind: "http"; status: number; headers: globalThis.Headers }
  /** A problem-details fault from the service: branch on `code`; `detail` is developer text, not for end users. */
  | { kind: "framework"; status: number; code: string; detail?: string; headers: globalThis.Headers };

export type __PREFIX__HttpOptions = {
  fetch?: typeof globalThis.fetch;
  headers?: { [name: string]: string };
  /** Compatible projects closed response objects onto known fields. Requests remain schema-checked. */
  responsePolicy?: "compatible" | "strict";
  // @upload {
  /** Sends an upload whose call asks for progress (`fetch` reports none); by default
   *  through XMLHttpRequest, for a client on the global fetch. A client given its
   *  own `fetch` sends uploads through it, without progress, unless it supplies
   *  this too (with the same treatment: a session token, a refresh on 401). */
  uploadWithProgress?: (
    url: globalThis.URL,
    init: globalThis.RequestInit,
    onProgress: (progress: { loaded: number; total: number }) => void,
  ) => Promise<globalThis.Response>;
  // @upload }
};

/** What an application error carries besides its value: the HTTP status it was answered with,
 *  and the response's headers (a request id, a `Retry-After`). */
export type __PREFIX__HttpErrorContext = { status: number; headers: globalThis.Headers };

export type __PREFIX__Client = __PREFIX__Calls<__PREFIX__HttpFailure, __PREFIX__HttpErrorContext>;

/** Positional calls; JSON codecs and HTTP routing come from the contract binding. */
export function create__PREFIX__Client(
  baseUrl: string,
  options: __PREFIX__HttpOptions = {},
): __PREFIX__Client {
  const base = new globalThis.URL(baseUrl);
  if (!["http:", "https:"].includes(base.protocol) || base.href.includes("?") || base.href.includes("#")
      || base.username || base.password) {
    throw new globalThis.TypeError("base URL must be HTTP(S), without credentials, query, or fragment");
  }
  // Where the service's RFC 9457 problem types live, when its contract
  // declares them: problem details count only when their `type` is this base,
  // a slash, and the code with underscores as hyphens.
  const problemTypes: string | null = __PROBLEM_TYPES__;
  const fetcher = options.fetch ?? globalThis.fetch.bind(globalThis);
  const defaultHeaders = new globalThis.Headers(options.headers);
  const responsePolicy = options.responsePolicy ?? "compatible";
  if (responsePolicy !== "compatible" && responsePolicy !== "strict") {
    throw new globalThis.TypeError("responsePolicy must be compatible or strict");
  }

  type __SplinekitWire =
    | ["null" | "string" | "boolean"]
    | ["string", "uuid" | "date-time" | "date" | "uri" | "decimal"]
    | ["string", "integer", boolean, number]
    | ["integer", boolean, number]
    | ["number", number]
    | ["literal" | "ref", string]
    | ["array" | "map", __SplinekitWire]
    | ["tuple" | "union", __SplinekitWire[]]
    | ["object", boolean, [string, string, __SplinekitWire, boolean][]];
  const definitions: { [name: string]: __SplinekitWire } = /*__DEFINITIONS__*/;
  const object = (value: unknown): value is { [name: string]: unknown } =>
    value !== null && typeof value === "object" && !globalThis.Array.isArray(value);
  const owns = (value: object, name: string): boolean => globalThis.Object.prototype.hasOwnProperty.call(value, name);
  // Integer strings compare digits against the type's limit, so no BigInt is needed.
  const limits: { [key: string]: string } = {
    u64: "18446744073709551615", i64: "9223372036854775807", n64: "9223372036854775808",
    u128: "340282366920938463463374607431768211455",
    i128: "170141183460469231731687303715884105727",
    n128: "170141183460469231731687303715884105728",
  };
  // Calendar check without Date, whose parsers differ between engines and
  // accept impossible dates such as February 30.
  const day = (year: string, month: string, date: string): boolean => {
    const y = +year, m = +month, d = +date;
    const leap = y % 4 === 0 && (y % 100 !== 0 || y % 400 === 0);
    const days = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][m - 1];
    return days !== undefined && d >= 1 && d <= days;
  };
  const formatted = (
    value: string,
    schema: ["string", "uuid" | "date-time" | "date" | "uri" | "decimal"] | ["string", "integer", boolean, number],
  ): boolean => {
    switch (schema[1]) {
      case "uuid": return /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/.test(value);
      case "date-time": {
        const m = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(\.\d+)?(Z|[+-](\d{2}):(\d{2}))$/.exec(value);
        return m !== null && day(m[1]!, m[2]!, m[3]!) && +m[4]! <= 23 && +m[5]! <= 59 && +m[6]! <= 60
          && (m[8] === "Z" || (+m[9]! <= 23 && +m[10]! <= 59));
      }
      case "date": {
        const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(value);
        return m !== null && day(m[1]!, m[2]!, m[3]!);
      }
      case "uri": try { new globalThis.URL(value); return true; } catch { return false; }
      case "decimal": return /^-?(0|[1-9][0-9]*)(\.[0-9]+)?$/.test(value);
      case "integer": {
        if (!(schema[2] ? /^(0|-?[1-9][0-9]*)$/ : /^(0|[1-9][0-9]*)$/).test(value)) return false;
        const negative = value.startsWith("-");
        const digits = negative ? value.slice(1) : value;
        const limit = limits[`${schema[2] ? (negative ? "n" : "i") : "u"}${schema[3]}`];
        return limit !== undefined
          && (digits.length < limit.length || (digits.length === limit.length && digits <= limit));
      }
    }
  };
  // Schema steps a value may take before it's refused: a guard against
  // runaway recursion, not a limit on data. Room for anything serde_json parses
  // (128 levels): one level of a JSON value is three steps (its reference, the
  // union, the list or object), plus the wrapper.
  const traversalLimit = 512;
  const valid = (value: unknown, schema: __SplinekitWire, depth = 0): boolean => {
    if (depth > traversalLimit) return false;
    const child = (value: unknown, schema: __SplinekitWire): boolean => valid(value, schema, depth + 1);
    switch (schema[0]) {
      case "null": return value === null;
      case "string": return typeof value === "string" && (schema.length === 1 || formatted(value, schema));
      case "boolean": return typeof value === "boolean";
      case "number": return typeof value === "number" && globalThis.Number.isFinite(value)
        && (schema[1] === 64 || globalThis.Math.abs(value) <= 3.4028234663852886e38);
      case "integer": {
        if (schema[2] === 53) {
          return typeof value === "number" && globalThis.Number.isSafeInteger(value) && (schema[1] || value >= 0);
        }
        const bound = 2 ** (schema[2] - (schema[1] ? 1 : 0));
        return typeof value === "number" && globalThis.Number.isInteger(value)
          && value >= (schema[1] ? -bound : 0) && value < bound;
      }
      case "literal": return value === schema[1];
      case "ref": {
        const target = owns(definitions, schema[1]) ? definitions[schema[1]] : undefined;
        return target !== undefined && child(value, target);
      }
      case "array": return globalThis.Array.isArray(value) && value.every(v => child(v, schema[1]));
      case "map": return object(value) && globalThis.Object.values(value).every(v => child(v, schema[1]));
      case "tuple": return globalThis.Array.isArray(value) && value.length === schema[1].length
        && schema[1].every((s, i) => child(value[i], s));
      case "union": return schema[1].some(s => child(value, s));
      case "object": return object(value)
        && schema[2].every(([name, , type, optional]) => owns(value, name) ? child(value[name], type) : optional)
        && (schema[1] || globalThis.Object.keys(value).every(name => schema[2].some(f => f[0] === name)));
    }
  };
  const same = (a: unknown, b: unknown): boolean => {
    if (a === b) return true;
    if (globalThis.Array.isArray(a) && globalThis.Array.isArray(b)) {
      return a.length === b.length && a.every((v, i) => same(v, b[i]));
    }
    return object(a) && object(b) && globalThis.Object.keys(a).length === globalThis.Object.keys(b).length
      && globalThis.Object.keys(a).every(key => owns(b, key) && same(a[key], b[key]));
  };
  // Undefined is a failure sentinel: parsed JSON cannot contain it. Decoding
  // projects wire names onto TypeScript property names and keeps extra fields
  // from leaking into returned values or strict Rust DTOs; encoding maps
  // property names back to the wire and refuses unknown properties.
  const walk = (value: unknown, schema: __SplinekitWire, encoding: boolean, depth = 0): unknown => {
    if (depth >= traversalLimit) return undefined;
    const child = (value: unknown, schema: __SplinekitWire): unknown => walk(value, schema, encoding, depth + 1);
    switch (schema[0]) {
      case "ref": {
        const target = owns(definitions, schema[1]) ? definitions[schema[1]] : undefined;
        return target === undefined ? undefined : child(value, target);
      }
      case "object": {
        if (!object(value)) return undefined;
        const [from, to] = encoding ? [1, 0] as const : [0, 1] as const;
        const known = new globalThis.Set(schema[2].map(f => f[from]));
        const written = new globalThis.Set(schema[2].map(f => f[to]));
        if ((encoding || responsePolicy === "strict") && !schema[1]
            && globalThis.Object.keys(value).some(name => !known.has(name))) return undefined;
        const entries: [string, unknown][] = schema[1]
          ? globalThis.Object.entries(value).filter(([name]) => !known.has(name) && !written.has(name)) : [];
        for (const field of schema[2]) {
          if (!owns(value, field[from])) {
            if (!field[3]) return undefined;
            continue;
          }
          const result = child(value[field[from]], field[2]);
          if (result === undefined) return undefined;
          entries.push([field[to], result]);
        }
        // fromEntries creates own data properties even for names like __proto__.
        return globalThis.Object.fromEntries(entries);
      }
      case "map": {
        if (!object(value)) return undefined;
        const entries: [string, unknown][] = [];
        for (const [name, entry] of globalThis.Object.entries(value)) {
          const decoded = child(entry, schema[1]);
          if (decoded === undefined) return undefined;
          entries.push([name, decoded]);
        }
        return globalThis.Object.fromEntries(entries);
      }
      case "array": {
        if (!globalThis.Array.isArray(value)) return undefined;
        const decoded = value.map(v => child(v, schema[1]));
        return decoded.some(v => v === undefined) ? undefined : decoded;
      }
      case "tuple": {
        if (!globalThis.Array.isArray(value) || value.length !== schema[1].length) return undefined;
        const decoded = schema[1].map((s, i) => child(value[i], s));
        return decoded.some(v => v === undefined) ? undefined : decoded;
      }
      case "union": {
        let result: unknown;
        for (const alternative of schema[1]) {
          const candidate = child(value, alternative);
          if (candidate !== undefined) {
            if (result !== undefined && !same(result, candidate)) return undefined;
            result = candidate;
          }
        }
        return result;
      }
      default: return valid(value, schema, depth) ? value : undefined;
    }
  };
  const project = (value: unknown, schema: __SplinekitWire): unknown => walk(value, schema, false);
  type __SplinekitPlan = {
    method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
    path: string; body: string | null; status: number;
    // @upload {
    /** An upload's most bytes (its file is the body), or null. */
    upload: number | null;
    // @upload }
    paths: string[]; queries: [string, boolean][];
    input: __SplinekitWire; output: __SplinekitWire;
    /** Declared application errors: [status (0 = any), codes, wire shape]. */
    errors: [number, string[], __SplinekitWire][];
  };
  const message = (error: unknown): string => error instanceof globalThis.Error ? error.message : globalThis.String(error);
  // @upload {
  const uploadWithProgress = options.uploadWithProgress;
  const ownFetch = options.fetch !== undefined;
  type __SplinekitUpload = Blob | Uint8Array | { data: Blob | Uint8Array; contentType?: string };
  type __SplinekitUploadOptions = {
    signal?: AbortSignal;
    onUploadProgress?: (progress: { loaded: number; total: number }) => void;
  };
  // XMLHttpRequest as far as an upload uses it, so a client typed without the
  // DOM library still compiles; it's only there in browsers.
  type __SplinekitXhr = {
    open(method: string, url: string): void;
    setRequestHeader(name: string, value: string): void;
    getAllResponseHeaders(): string;
    send(body: unknown): void;
    abort(): void;
    readonly status: number;
    readonly responseText: string;
    upload: { onprogress: ((event: { loaded: number; total: number; lengthComputable: boolean }) => void) | null };
    onload: (() => void) | null;
    onerror: (() => void) | null;
    onabort: (() => void) | null;
  };
  // Upload progress needs XMLHttpRequest: fetch reports none.
  const sendWithProgress = (
    url: globalThis.URL,
    init: globalThis.RequestInit,
    onProgress: (progress: { loaded: number; total: number }) => void,
  ): Promise<globalThis.Response> => new globalThis.Promise((resolve, reject) => {
    const Xhr = (globalThis as unknown as { XMLHttpRequest: new () => __SplinekitXhr }).XMLHttpRequest;
    const request = new Xhr();
    const signal = init.signal;
    if (signal?.aborted) {
      reject(new globalThis.Error("the upload was cancelled"));
      return;
    }
    request.open(init.method ?? "GET", url.toString());
    new globalThis.Headers(init.headers).forEach((value, name) => request.setRequestHeader(name, value));
    request.upload.onprogress = (event) =>
      onProgress({ loaded: event.loaded, total: event.lengthComputable ? event.total : event.loaded });
    request.onload = () => {
      const headers = new globalThis.Headers();
      for (const line of request.getAllResponseHeaders().split(/\r?\n/)) {
        const colon = line.indexOf(":");
        if (colon > 0) headers.append(line.slice(0, colon).trim(), line.slice(colon + 1).trim());
      }
      const empty = [204, 205, 304].includes(request.status);
      resolve(new globalThis.Response(empty ? null : request.responseText, { status: request.status, headers }));
    };
    request.onerror = () => reject(new globalThis.Error("the upload failed to send"));
    request.onabort = () => reject(new globalThis.Error("the upload was cancelled"));
    signal?.addEventListener("abort", () => request.abort(), { once: true });
    request.send(init.body);
  });
  // @upload }
  const jsonType = (response: globalThis.Response): boolean => {
    const type = response.headers.get("content-type")?.split(";")[0]?.trim().toLowerCase();
    return type === "application/json" || (type?.startsWith("application/") === true && type.endsWith("+json"));
  };
  // @upload {
  const call = async <O, E>(
    plan: __SplinekitPlan,
    argumentsObject: unknown,
    upload?: __SplinekitUpload,
    options?: __SplinekitUploadOptions,
  ): Promise<__PREFIX__Result<O, E, __PREFIX__HttpFailure, __PREFIX__HttpErrorContext>> => {
  // @upload } else {
  const call = async <O, E>(plan: __SplinekitPlan, argumentsObject: unknown): Promise<__PREFIX__Result<O, E, __PREFIX__HttpFailure, __PREFIX__HttpErrorContext>> => {
  // @upload }
    let url: globalThis.URL;
    let init: globalThis.RequestInit;
    try {
      // Encode the JSON representation, including omitted undefined properties,
      // onto wire names while validating it.
      const normalized: unknown = globalThis.JSON.parse(globalThis.JSON.stringify(argumentsObject));
      const input = walk(normalized, plan.input, true);
      if (!object(input)) {
        return { ok: false, error: { kind: "encode", message: "arguments do not match the input schema" } };
      }
      let path = plan.path;
      for (const name of plan.paths) {
        const value = globalThis.String(input[name]);
        if (!value || value === "." || value === "..") throw new globalThis.TypeError("invalid path argument");
        path = path.replace(`{${name}}`, globalThis.encodeURIComponent(value));
      }
      url = new globalThis.URL(base.toString());
      url.pathname = base.pathname.replace(/\/+$/, "") + path;
      for (const [name, optional] of plan.queries) {
        const value = input[name];
        if ((value === null || value === undefined) && optional) continue;
        url.searchParams.append(name, globalThis.String(value));
      }
      const headers = new globalThis.Headers(defaultHeaders);
      headers.set("accept", "application/json");
      init = { method: plan.method, headers, redirect: "manual" };
      if (plan.body !== null) {
        const body = globalThis.JSON.stringify(input[plan.body]);
        if (body === undefined) throw new globalThis.TypeError("missing body argument");
        headers.set("content-type", "application/json");
        init.body = body;
      }
      // @upload {
      if (plan.upload !== null) {
        // The file is the whole body, with its media type.
        const bare = upload instanceof globalThis.Blob || upload instanceof globalThis.Uint8Array;
        const data = bare ? upload : upload?.data;
        if (!(data instanceof globalThis.Blob || data instanceof globalThis.Uint8Array)) {
          throw new globalThis.TypeError("missing file: a Blob, a Uint8Array, or { data, contentType }");
        }
        // One known to be over the limit isn't sent: the server would refuse
        // it, maybe while it's still being sent.
        const size = data instanceof globalThis.Blob ? data.size : data.byteLength;
        if (size > plan.upload) {
          throw new globalThis.TypeError(`the upload is ${size} bytes; this operation takes at most ${plan.upload}`);
        }
        const declared = bare ? undefined : upload?.contentType;
        headers.set("content-type", declared
          ?? (data instanceof globalThis.Blob && data.type !== "" ? data.type : "application/octet-stream"));
        init.body = data as globalThis.BodyInit;
        if (options?.signal !== undefined) init.signal = options.signal;
      }
      // @upload }
    } catch (error) {
      return { ok: false, error: { kind: "encode", message: message(error) } };
    }
    let response: globalThis.Response;
    // @upload {
    try {
      const progress = plan.upload !== null ? options?.onUploadProgress : undefined;
      // XMLHttpRequest only for a client on the global fetch: one given its
      // own fetch (a session token, a refresh on 401) keeps it, without
      // progress, unless it names a progress sender too.
      const progressSender = uploadWithProgress
        ?? (!ownFetch
          && typeof (globalThis as { XMLHttpRequest?: unknown }).XMLHttpRequest === "function"
          ? sendWithProgress : undefined);
      response = progress !== undefined && progressSender !== undefined
        ? await progressSender(url, init, progress)
        : await fetcher(url, init);
    }
    // @upload } else {
    try { response = await fetcher(url, init); }
    // @upload }
    catch (error) { return { ok: false, error: { kind: "transport", message: message(error) } }; }
    const success = response.status === plan.status;
    if (success && response.status === 204) {
      if (response.headers.has("content-length") || response.headers.has("transfer-encoding")) {
        return { ok: false, error: { kind: "protocol", message: "invalid 204 response headers", headers: response.headers } };
      }
      let text: string;
      try { text = await response.text(); }
      catch (error) { return { ok: false, error: { kind: "transport", message: message(error) } }; }
      return text.length === 0
        ? { ok: true, value: undefined as O }
        : { ok: false, error: { kind: "protocol", message: "204 response must have an empty body", headers: response.headers } };
    }
    if (success && !jsonType(response)) {
      return { ok: false, error: { kind: "protocol", message: "invalid success response headers", headers: response.headers } };
    }
    if (!success && response.status < 400) {
      return { ok: false, error: { kind: "protocol", message: `unexpected success/redirect status ${response.status}`, headers: response.headers } };
    }
    if (!success && !jsonType(response)) {
      return { ok: false, error: { kind: "http", status: response.status, headers: response.headers } };
    }
    let text: string;
    try { text = await response.text(); }
    catch (error) { return { ok: false, error: { kind: "transport", message: message(error) } }; }
    let value: unknown;
    try { value = globalThis.JSON.parse(text); }
    catch (error) {
      return success
        ? { ok: false, error: { kind: "protocol", message: message(error), headers: response.headers } }
        : { ok: false, error: { kind: "http", status: response.status, headers: response.headers } };
    }
    if (success) {
      const decoded = project(value, plan.output);
      return decoded !== undefined
        ? { ok: true, value: decoded as O }
        : { ok: false, error: { kind: "protocol", message: "response does not match the output schema", headers: response.headers } };
    }
    // Problem details carrying this status and a code (and the service's own
    // `type` for that code, when it declares problem types); anything else (a
    // proxy's page, a gateway's JSON) is an unrecognized HTTP failure.
    if (!object(value) || value.status !== response.status || typeof value.code !== "string"
        || (problemTypes !== null && value.type !== `${problemTypes}/${value.code.replace(/_/g, "-")}`)) {
      return { ok: false, error: { kind: "http", status: response.status, headers: response.headers } };
    }
    const code = value.code;
    // A code the operation declares at this status is an application error
    // and must decode as one; any other code is a framework fault.
    const declared = plan.errors.find(([status, codes]) => (status === 0 || status === response.status) && codes.includes(code));
    if (declared !== undefined) {
      // fromEntries defines properties, so a `__proto__` key stays data.
      const fields = globalThis.Object.fromEntries(globalThis.Object.entries(value)
        .filter(([name]) => !["type", "title", "status", "detail", "instance"].includes(name)));
      const decoded = project(fields, declared[2]);
      return decoded !== undefined
        ? { ok: false, error: { kind: "application", status: response.status, headers: response.headers, value: decoded as E } }
        : { ok: false, error: { kind: "protocol", message: "application error does not match its declared schema", headers: response.headers } };
    }
    return {
      ok: false,
      error: typeof value.detail === "string"
        ? { kind: "framework", status: response.status, code, detail: value.detail, headers: response.headers }
        : { kind: "framework", status: response.status, code, headers: response.headers },
    };
  };
  return {
/*__METHODS__*/
  };
}
