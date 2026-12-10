import assert from "node:assert/strict";
import { pathToFileURL } from "node:url";
import { createUsersClient } from "./generated.ts";

// A failure that came with a response carries its headers (a request id, a
// Retry-After); compare the rest as plain data.
const bare = (result) => {
  if (result.ok || result.error.headers === undefined) return result;
  assert.ok(result.error.headers instanceof Headers, "a response failure's headers are Headers");
  const { headers: _headers, ...error } = result.error;
  return { ok: false, error };
};

const base = process.argv[2];
const { createEchoClient } = await import(pathToFileURL(process.argv[3]).href);
const client = createUsersClient(base);
assert.equal((await client.get("user_1")).value.displayName, "Zach");
const created = await client.create({ displayName: "TypeScript" });
assert.equal(created.ok, true);
assert.deepEqual(await client.get(created.value.id), created);
const id = created.value.id;
const replaced = await client.replace(id, { displayName: "Replacement", bio: "original bio" });
assert.equal(replaced.ok, true);
assert.deepEqual(await client.replace(id, { displayName: "Replacement", bio: "original bio" }), replaced);
assert.deepEqual(await client.update(id, {}), replaced);
const renamed = await client.update(id, { displayName: "Partial" });
assert.equal(renamed.value.bio, "original bio");
const updatedBio = await client.update(id, { bio: "new bio" });
assert.equal(updatedBio.value.displayName, "Partial");
assert.equal(updatedBio.value.bio, "new bio");
const clearedBio = await client.update(id, { bio: null });
assert.equal(clearedBio.value.displayName, "Partial");
assert.equal(clearedBio.value.bio, null);
assert.equal((await client.update(id, { displayName: null })).error.kind, "encode");
assert.equal((await client.update(id, { typo: true })).error.kind, "encode");
assert.deepEqual(await client.delete(id), { ok: true, value: undefined });
assert.equal((await client.get(id)).error.kind, "application");
assert.equal((await client.delete(id)).error.kind, "application");
assert.deepEqual(bare(await client.get("missing")), {
  ok: false, error: { kind: "application", status: 404, value: { code: "not_found" } },
});
const invalid = await client.create({ displayName: " " });
assert.equal(invalid.error.kind, "application");
assert.equal(invalid.error.value.code, "invalid_name");

const echo = createEchoClient(base);

// Uploads: the file is the body, the name in the path.
assert.deepEqual(await echo.upload("a b.txt", new Blob(["hello"], { type: "text/plain" })), {
  ok: true, value: { name: "a b.txt", bytes: 5, contentType: "text/plain" },
});
assert.deepEqual((await echo.upload("raw", new Uint8Array([1, 2, 3]))).value,
  { name: "raw", bytes: 3, contentType: "application/octet-stream" });
assert.equal((await echo.upload("typed", { data: new Uint8Array([1]), contentType: "text/plain" })).value.contentType,
  "text/plain");
// One known to be over the limit isn't sent.
const tooLarge = await echo.upload("big.txt", new Blob([new Uint8Array(1025)], { type: "text/plain" }));
assert.equal(tooLarge.error.kind, "encode");
assert.match(tooLarge.error.message, /1025 bytes/);
const unaccepted = await echo.upload("p.png", new Blob(["x"], { type: "image/png" }));
assert.equal(unaccepted.error.code, "unsupported_media_type");
assert.equal((await echo.upload("none", "not a file")).error.kind, "encode");
const cancelled = new AbortController();
cancelled.abort();
assert.equal((await echo.upload("c.txt", new Blob(["x"], { type: "text/plain" }), { signal: cancelled.signal })).error.kind,
  "transport");
// Progress goes through XMLHttpRequest; this stand-in sends with fetch.
const progress = [];
globalThis.XMLHttpRequest = class {
  upload = { onprogress: null };
  onload = null; onerror = null; onabort = null;
  status = 0; responseText = ""; #headers = new Headers(); #method = "GET"; #url = "";
  #responseHeaders = "";
  open(method, url) { this.#method = method; this.#url = url; }
  setRequestHeader(name, value) { this.#headers.set(name, value); }
  getAllResponseHeaders() { return this.#responseHeaders; }
  abort() { this.onabort?.(); }
  send(body) {
    const size = body instanceof Blob ? body.size : body.byteLength;
    this.upload.onprogress?.({ loaded: size, total: size, lengthComputable: true });
    fetch(this.#url, { method: this.#method, headers: this.#headers, body }).then(async (response) => {
      this.status = response.status;
      this.responseText = await response.text();
      this.#responseHeaders = [...response.headers].map(([name, value]) => `${name}: ${value}`).join("\r\n");
      this.onload?.();
    }, () => this.onerror?.());
  }
};
const followed = await echo.upload("p.txt", new Blob(["hello"], { type: "text/plain" }), {
  onUploadProgress: (sent) => progress.push(sent),
});
assert.deepEqual(followed, { ok: true, value: { name: "p.txt", bytes: 5, contentType: "text/plain" } });
assert.deepEqual(progress, [{ loaded: 5, total: 5 }]);
// A client given its own fetch (a session token, say) and no progress sender
// keeps its fetch: no progress, but never a call without its treatment.
let ownFetchCalls = 0;
const ownFetch = createEchoClient(base, {
  fetch: async (...args) => { ownFetchCalls++; return fetch(...args); },
});
const viaOwnFetch = await ownFetch.upload("f.txt", new Blob(["f"], { type: "text/plain" }), {
  onUploadProgress: () => {},
});
assert.equal(viaOwnFetch.ok, true);
assert.equal(ownFetchCalls, 1);
delete globalThis.XMLHttpRequest;
// A wrapped fetch's treatment (a session token, say) reaches those uploads
// through the client's own progress sender.
const sentWith = [];
const wrapped = createEchoClient(base, {
  uploadWithProgress: async (url, init, onProgress) => {
    sentWith.push(new Headers(init.headers).get("content-type"));
    onProgress({ loaded: 1, total: 1 });
    return fetch(url, init);
  },
});
const viaWrapper = await wrapped.upload("w.txt", new Blob(["w"], { type: "text/plain" }), { onUploadProgress: () => {} });
assert.equal(viaWrapper.ok, true);
assert.deepEqual(sentWith, ["text/plain"]);
assert.deepEqual(await echo.health(), { ok: true, value: null });
assert.deepEqual(await echo.noContent(), { ok: true, value: undefined });
assert.deepEqual(await echo.command(false), { ok: true, value: undefined });
assert.deepEqual(bare(await echo.command(true)), { ok: false, error: { kind: "application", status: 400, value: { code: "rejected" } } });
const value = "slash/space ?#%ü";
const note = "query &+?/ü";
assert.deepEqual(await echo.inspect(value, -7, true, note), { ok: true, value: { value, count: -7, flag: true, note } });
assert.equal((await echo.inspect("plain", 0, false, null)).value.note, null);
assert.equal((await echo.inspect("..", 0, false, null)).error.kind, "encode");
assert.equal((await echo.inspect("plain", 2147483648, false, null)).error.kind, "encode");

const formats = {
  id: "0191f1b2-7c4e-7a3b-9f1e-2a3b4c5d6e7f", at: "2026-11-11T05:06:53.123Z", day: "2026-11-11",
  link: "https://example.test/a?b=c", amount: "-12.50", big: "18446744073709551615",
  safe: -9007199254740991, ratio: 0.25, total: "18446744073709551615", limit: null, status: "past_due",
};
assert.deepEqual(await echo.formats(formats), { ok: true, value: formats });
for (const [field, value] of [
  ["at", "2026-11-11T05:06:53.123456789Z"], ["at", "2016-12-31T23:59:60+05:30"], ["day", "2024-02-29"],
  ["total", "0"], ["limit", 9007199254740991],
  // An open enum sends and receives values this client doesn't know.
  ["status", "paused"],
]) {
  assert.equal((await echo.formats({ ...formats, [field]: value })).ok, true, `${field}=${value}`);
}
for (const [field, value] of [
  ["id", "0191f1b2"], ["at", "2026-11-11 05:06"], ["at", "2026-02-30T00:00:00Z"], ["at", "2026-11-11T24:00:00Z"],
  ["at", "2026-11-11T05:06:53+24:00"], ["day", "2026-02-30"], ["day", "2026-02-29"], ["day", "2026-13-01"],
  ["link", "relative"],
  ["amount", "1e5"], ["amount", "01.5"], ["big", "18446744073709551616"], ["big", "-1"],
  ["safe", 9007199254740992], ["ratio", Infinity],
  ["total", "007"], ["total", "+7"], ["total", 7], ["total", "18446744073709551616"], ["limit", 9007199254740992],
  ["status", 7], ["status", null],
]) {
  assert.equal((await echo.formats({ ...formats, [field]: value })).error.kind, "encode", `${field}=${value}`);
}
const answering = (patch) => createEchoClient(base, {
  fetch: async () => new Response(JSON.stringify({ ...formats, ...patch }), {
    status: 200, headers: { "content-type": "application/json" },
  }),
});
for (const patch of [
  { id: "x" }, { big: "99999999999999999999" }, { safe: 2 ** 53 }, { ratio: "0.25" }, { total: "-1" }, { limit: "7" },
  { status: 7 },
]) {
  assert.equal((await answering(patch).formats(formats)).error.kind, "protocol", JSON.stringify(patch));
}
assert.equal((await answering({ status: "suspended" }).formats(formats)).value.status, "suspended");

// TypeScript uses camelCase names of the Rust fields; the wire keeps Serde's.
const named = {
  displayName: "Ada", kind: "admin", nestedItems: [{ itemCount: 1 }],
  byKey: { snake_key: { itemCount: 2 } }, maybeValue: null,
};
let sentBody;
const spying = createEchoClient(base, {
  fetch: async (url, init) => { sentBody = JSON.parse(init.body); return fetch(url, init); },
});
assert.deepEqual(await spying.named(named), { ok: true, value: named });
assert.deepEqual(sentBody, {
  display_name: "Ada", type: "admin", nested_items: [{ item_count: 1 }],
  by_key: { snake_key: { item_count: 2 } }, maybe_value: null,
});
for (const wrong of [{ ...named, display_name: "wire name" }, { ...named, type: "wire name" }, { ...named, extra: 1 }]) {
  assert.equal((await echo.named(wrong)).error.kind, "encode", JSON.stringify(wrong));
}
const { maybeValue: _optional, ...withoutOptional } = named;
assert.equal((await echo.named(withoutOptional)).ok, true, "an Option input may be omitted");
const { displayName: _required, ...withoutRequired } = named;
assert.equal((await echo.named(withoutRequired)).error.kind, "encode", "a required property stays required");

let requests = 0;
const checked = createUsersClient(base, { fetch: async (...args) => { requests++; return fetch(...args); } });
assert.equal((await checked.get({ id: "wrong wrapper" })).error.kind, "encode");
assert.equal((await checked.create({ displayName: "bad", tags: [1n] })).error.kind, "encode");
assert.equal(requests, 0);

// WHATWG Response forbids constructing a real 204 with a body. A fetch test
// double exercises an observable malformed body; framing errors use real headers.
const empty = createUsersClient(base, { fetch: async () => new Response(null, { status: 204 }) });
assert.deepEqual(await empty.delete("x"), { ok: true, value: undefined });
const changedUnitStatus = createEchoClient(base, {
  fetch: async () => new Response(null, { status: 204 }),
});
assert.equal((await changedUnitStatus.health()).error.kind, "protocol");
const emptyWithMetadata = createUsersClient(base, {
  fetch: async () => new Response(null, { status: 204, headers: { "content-type": "application/json" } }),
});
assert.deepEqual(await emptyWithMetadata.delete("x"), { ok: true, value: undefined });
for (const headers of [{ "content-length": "0" }, { "transfer-encoding": "chunked" }]) {
  const bad204 = createUsersClient(base, { fetch: async () => new Response(null, { status: 204, headers }) });
  assert.equal((await bad204.delete("x")).error.kind, "protocol");
}
const observableBody = createUsersClient(base, {
  fetch: async () => ({ status: 204, headers: new Headers(), text: async () => "null" }),
});
assert.equal((await observableBody.delete("x")).error.kind, "protocol");
const wrongDeleteStatus = createUsersClient(base, {
  fetch: async () => new Response("null", { status: 200, headers: { "content-type": "application/json" } }),
});
assert.equal((await wrongDeleteStatus.delete("x")).error.kind, "protocol");

const mock = (body, status = 200, headers = {}) => createUsersClient(base, {
  fetch: async () => new Response(body, { status, headers: { "content-type": "application/json", ...headers } }),
});
for (const bad of [
  mock("{}"),
  mock("{"),
  mock(JSON.stringify({ id: "x", displayName: "x" }), 201),
  // A declared code whose body doesn't decode as that error.
  mock(JSON.stringify({ status: 404, code: "invalid_name", details: 3 }), 404, { "content-type": "application/problem+json" }),
]) {
  assert.equal((await bad.get("x")).error.kind, "protocol");
}
// JSON that isn't problem details from this service: an unrecognized HTTP failure.
for (const [body, status] of [
  [{ kind: "application" }, 404],
  [{ status: "400", code: "bad" }, 400],
  [{ status: 500, code: "bad" }, 400],
  [{ status: 400 }, 400],
]) {
  assert.deepEqual(bare(await mock(JSON.stringify(body), status).get("x")), { ok: false, error: { kind: "http", status } });
}
const unavailable = mock("proxy error", 503, { "content-type": "text/html" });
assert.deepEqual(bare(await unavailable.get("x")), { ok: false, error: { kind: "http", status: 503 } });
const framework = mock(JSON.stringify({ status: 401, code: "unauthorized", detail: "token required" }),
  401, { "content-type": "application/problem+json" });
assert.deepEqual(bare(await framework.get("x")), {
  ok: false, error: { kind: "framework", status: 401, code: "unauthorized", detail: "token required" },
});
// An undeclared code is a fault with that code; `detail` is optional.
assert.deepEqual(bare(await mock(JSON.stringify({ status: 400, code: "bad" }), 400).get("x")), {
  ok: false, error: { kind: "framework", status: 400, code: "bad" },
});
// Each failure that came with a response keeps its headers.
const traced = { "x-request-id": "req-7" };
for (const [result, kind] of [
  [await mock(JSON.stringify({ status: 404, code: "not_found" }), 404, { "content-type": "application/problem+json", ...traced }).get("x"), "application"],
  [await mock(JSON.stringify({ status: 401, code: "unauthorized" }), 401, { "content-type": "application/problem+json", ...traced }).get("x"), "framework"],
  [await mock("proxy error", 502, { "content-type": "text/html", ...traced }).get("x"), "http"],
  [await mock("{", 200, traced).get("x"), "protocol"],
]) {
  assert.equal(result.error.kind, kind);
  assert.equal(result.error.headers.get("x-request-id"), "req-7", `${kind} keeps its response's headers`);
}
const transport = createUsersClient(base, { fetch: async () => { throw new TypeError("network unavailable"); } });
assert.equal((await transport.get("x")).error.kind, "transport");

let body;
const configured = createUsersClient(base, {
  headers: { "x-example": "configured" },
  fetch: async (url, init) => {
    assert.equal(init.headers.get("x-example"), "configured");
    body = JSON.parse(init.body);
    return fetch(url, init);
  },
});
assert.equal((await configured.create({ displayName: "Body mapping" })).ok, true);
assert.deepEqual(body, { displayName: "Body mapping" });
for (const invalid of ["relative", "ftp://example.test", "http://example.test?", "http://example.test#", "http://user:password@example.test"]) {
  assert.throws(() => createUsersClient(invalid), TypeError);
}
console.log("Generated TypeScript HTTP conformance passed");
