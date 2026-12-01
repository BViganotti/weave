"use strict";

/* Weave Studio — original vanilla JS. No external dependencies. */

const $ = (id) => document.getElementById(id);
const SVG_NS = "http://www.w3.org/2000/svg";

const app = {
  token: "",
  state: null,
  nodeById: new Map(),
  nodeByLabel: new Map(),
  view: "dashboard",
  selectedNode: null,
  lastRenderedSeq: 0,
  scenarioId: "",
  graph: {
    bounds: { x: 0, y: 0, w: 900, h: 600 },
    view: null,
    positions: new Map(),
    fitPending: true,
    zoom: 1,
  },
  source: null,
  refreshTimer: 0,
  inflight: false,
  pendingRefresh: false,
  toastTimer: 0,
  editing: false,
};

/* ------------------------------------------------------------------ */
/* basic helpers                                                      */
/* ------------------------------------------------------------------ */

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

function svg(tag, className, attrs) {
  const node = document.createElementNS(SVG_NS, tag);
  if (className) node.setAttribute("class", className);
  if (attrs) {
    for (const [key, value] of Object.entries(attrs)) {
      if (value !== null && value !== undefined) node.setAttribute(key, String(value));
    }
  }
  return node;
}

function clear(node) {
  if (!node) return;
  while (node.firstChild) node.removeChild(node.firstChild);
}

function clamp(value, min, max) {
  return Math.max(min, Math.min(max, value));
}

function humanBytes(bytes) {
  const n = Number(bytes || 0);
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function humanMicros(micros) {
  const n = Number(micros || 0);
  if (n < 1000) return `${n} µs`;
  if (n < 1000000) return `${(n / 1000).toFixed(2)} ms`;
  return `${(n / 1000000).toFixed(2)} s`;
}

function formatNumber(value) {
  if (!Number.isFinite(value)) return String(value);
  if (Number.isInteger(value) && Math.abs(value) < 1e15) {
    return value.toLocaleString("en-US");
  }
  const fixed = Math.abs(value) < 0.001 ? value.toExponential(3) : value.toFixed(4).replace(/0+$/, "").replace(/\.$/, "");
  return fixed;
}

function valueKind(value) {
  if (value === null || value === undefined) return "null";
  if (Array.isArray(value)) return "list";
  if (typeof value === "object" && Object.prototype.hasOwnProperty.call(value, "$blob")) return "blob";
  return typeof value;
}

function valueText(value, max = 60) {
  if (value === null || value === undefined) return "—";
  if (Array.isArray(value)) {
    const pieces = value.slice(0, 6).map((item) => valueText(item, 18));
    const suffix = value.length > 6 ? `, +${value.length - 6}` : "";
    const text = `[${pieces.join(", ")}${suffix}]`;
    return text.length > max ? `${text.slice(0, max - 1)}…` : text;
  }
  if (typeof value === "object") {
    if (typeof value.$blob === "string") {
      return `blob · ${humanBytes(value.$blob.length / 2)}`;
    }
    return JSON.stringify(value).slice(0, max);
  }
  if (typeof value === "string") {
    const quoted = JSON.stringify(value);
    return quoted.length > max ? `${quoted.slice(0, max - 1)}…` : quoted;
  }
  if (typeof value === "number") return formatNumber(value);
  if (typeof value === "boolean") return value ? "true" : "false";
  return String(value);
}

function shortId(id) {
  return `n${id}`;
}

function toast(message, kind = "info", ttl = 4200) {
  const node = $("toast");
  if (!node) return;
  node.textContent = message;
  node.className = `toast ${kind === "info" ? "" : kind}`.trim();
  node.hidden = false;
  clearTimeout(app.toastTimer);
  app.toastTimer = setTimeout(() => {
    node.hidden = true;
  }, ttl);
}

function setEngine(kind, text) {
  const pill = $("engine-pill");
  pill.classList.remove("live", "error");
  if (kind) pill.classList.add(kind);
  $("engine-text").textContent = text;
}

/* ------------------------------------------------------------------ */
/* token + API                                                        */
/* ------------------------------------------------------------------ */

function bootToken() {
  const params = new URLSearchParams(window.location.search);
  const fromUrl = params.get("token");
  if (fromUrl) {
    app.token = fromUrl;
    try {
      sessionStorage.setItem("weave-token", fromUrl);
    } catch (_) {
      /* private mode */
    }
    params.delete("token");
    const search = params.toString();
    history.replaceState(null, "", `${window.location.pathname}${search ? `?${search}` : ""}${window.location.hash}`);
  } else {
    try {
      app.token = sessionStorage.getItem("weave-token") || "";
    } catch (_) {
      app.token = "";
    }
  }
  $("token-state").textContent = app.token ? "token · session" : "cookie session";
}

function authHeaders(includeJson) {
  const headers = {};
  if (includeJson) headers["Content-Type"] = "application/json";
  if (app.token) headers["X-Weave-Token"] = app.token;
  return headers;
}

async function api(path, method = "GET", body = undefined) {
  const options = {
    method,
    credentials: "same-origin",
    headers: authHeaders(body !== undefined),
  };
  if (body !== undefined) options.body = JSON.stringify(body);
  let response;
  try {
    response = await fetch(path, options);
  } catch (error) {
    setEngine("error", "offline");
    throw new Error(`network: ${error.message}`);
  }
  const text = await response.text();
  let data = null;
  try {
    data = text ? JSON.parse(text) : null;
  } catch (_) {
    data = null;
  }
  if (!response.ok) {
    if (response.status === 401) setEngine("error", "unauthorized");
    const message = data && data.error ? data.error.message : `${response.status} ${response.statusText}`;
    throw new Error(message);
  }
  return data;
}

function scheduleRefresh(delay = 40) {
  clearTimeout(app.refreshTimer);
  app.refreshTimer = setTimeout(() => refreshState(), delay);
}

async function refreshState(force = false) {
  if (app.editing && !force) {
    app.pendingRefresh = true;
    return;
  }
  if (app.inflight) {
    app.pendingRefresh = true;
    return;
  }
  app.inflight = true;
  try {
    const state = await api("/api/state");
    applyState(state);
    setEngine("live", `live · ${app.state.stats.generation ? `seq ${app.state.stats.generation}` : "ready"}`);
    app.pendingRefresh = false;
  } catch (error) {
    if (!/unauthorized/.test(error.message)) {
      setEngine("error", "disconnected");
      toast(error.message, "error");
    }
  } finally {
    app.inflight = false;
    if (app.pendingRefresh) {
      app.pendingRefresh = false;
      scheduleRefresh(60);
    }
  }
}

function applyState(state) {
  if (!state || !state.graph) throw new Error("malformed state");
  const scenarioChanged = app.scenarioId !== state.scenario.id;
  app.state = state;
  app.scenarioId = state.scenario.id;
  app.nodeById = new Map();
  app.nodeByLabel = new Map();
  for (const node of state.graph.nodes) {
    app.nodeById.set(node.id, node);
    app.nodeByLabel.set(node.label, node);
  }
  if (app.selectedNode !== null && !app.nodeById.has(app.selectedNode)) {
    app.selectedNode = null;
  }
  if (scenarioChanged) {
    app.graph.fitPending = true;
    app.lastRenderedSeq = 0;
  }
  renderAll();
}

/* ------------------------------------------------------------------ */
/* rendering                                                          */
/* ------------------------------------------------------------------ */

function renderAll() {
  if (!app.state) return;
  renderChrome();
  renderDashboard();
  renderCache();
  renderQueries();
  renderTimeline();
  if (app.view === "graph") renderGraph();
  renderInspector();
  const last = app.state.last_report;
  if (last && last.seq > app.lastRenderedSeq) app.lastRenderedSeq = last.seq;
}

function renderChrome() {
  const scenario = app.state.scenario;
  $("dashboard-title").textContent = scenario.title;
  $("scenario-description").textContent = scenario.description;
  $("version").textContent = app.state.server.version;
  const select = $("scenario-select");
  clear(select);
  for (const option of app.state.scenarios) {
    const node = el("option", null, option.title);
    node.value = option.id;
    node.title = option.description;
    select.appendChild(node);
  }
  select.value = scenario.id;
  $("footer-stats").textContent = `${app.state.graph.node_count} nodes · ${app.state.graph.edge_count} observed edges · ${humanBytes(app.state.graph.value_bytes)} of values`;
  const last = app.state.last_report;
  if (last) {
    $("last-trace").textContent = last.trace_short;
    $("last-trace").title = last.trace;
    $("last-trace-meta").textContent = `${last.kind} #${last.seq} · ${humanMicros(last.elapsed_micros)} · ${last.changed_count} values`;
  } else {
    $("last-trace").textContent = "—";
    $("last-trace-meta").textContent = "waiting for a commit";
  }
  $("engine-text").textContent = `live · ${app.state.stats.generation ? `seq ${app.state.stats.generation}` : "ready"}`;
}

function metric(label, value, tone, sub) {
  const card = el("article", "metric");
  card.appendChild(el("span", "metric-label", label));
  card.appendChild(el("span", `metric-value${tone ? ` ${tone}` : ""}`, value));
  if (sub) card.appendChild(el("span", "metric-sub", sub));
  return card;
}

function renderDashboard() {
  const state = app.state;
  const last = state.last_report;
  const strip = $("metric-strip");
  clear(strip);
  const observed = state.graph.edge_count;
  const dirty = last ? last.dirty.length : 0;
  const recomputed = last ? last.recomputed.length : 0;
  const cacheHits = last ? last.cache_hits.length : 0;
  const cacheStats = state.cache && state.cache.stats ? state.cache.stats : null;
  strip.appendChild(metric("nodes", state.graph.node_count, "accent", `${observed} observed edges`));
  strip.appendChild(metric("last affected", dirty, dirty ? "accent" : "", last ? `seq ${last.seq}` : "no commits"));
  strip.appendChild(metric("recomputed", recomputed, "teal", `${cacheHits} served by cache`));
  strip.appendChild(metric("cache", cacheStats ? cacheStats.hits : 0, "blue", cacheStats ? `${cacheStats.entries} entries · ${humanBytes(cacheStats.bytes)}` : "disabled"));
  strip.appendChild(metric("generation", state.stats.generation, "", `${state.stats.commits} commits · ${state.stats.failures} rollbacks`));

  renderSheet();
  renderActivity();
  renderNotes();
}

function reportNodeSet(field) {
  const last = app.state && app.state.last_report;
  if (!last) return new Set();
  return new Set((last[field] || []).map((id) => Number(id)));
}

function renderSheet() {
  const grid = $("dashboard-grid");
  clear(grid);
  const state = app.state;
  const dirty = reportNodeSet("dirty");
  const hits = reportNodeSet("cache_hits");
  const changed = new Set((state.last_report ? state.last_report.changes : []).map((change) => change.node));
  const fresh = state.last_report && state.last_report.seq > app.lastRenderedSeq;
  const cells = state.scenario.cells.slice().sort((a, b) => a.row - b.row || a.col - b.col);
  for (const cell of cells) {
    const node = app.nodeByLabel.get(cell.label);
    if (!node) continue;
    const card = el("article", `cell role-${cell.role}`);
    if (dirty.has(node.id)) card.classList.add("affected");
    if (hits.has(node.id)) card.classList.add("cached");
    if (fresh && changed.has(node.id)) card.classList.add("just-changed");
    card.dataset.node = node.id;
    const top = el("div", "cell-top");
    top.appendChild(el("span", "cell-label", node.label));
    top.appendChild(el("span", "cell-rev", `r${node.revision}`));
    card.appendChild(top);

    if (node.recipe === "const" && isEditable(node.value)) {
      card.appendChild(editControl(node, card));
      const note = el("span", "cell-edit-note", "edit · enter to commit");
      card.appendChild(note);
    } else {
      const kind = valueKind(node.value);
      const value = el("div", `cell-value ${kind === "string" ? "string" : kind === "boolean" ? "bool" : kind === "null" ? "muted" : ""}`, valueText(node.value, 60));
      value.title = valueText(node.value, 400);
      card.appendChild(value);
      card.appendChild(el("div", "cell-hint", cell.hint));
    }
    card.addEventListener("click", (event) => {
      if (event.target.closest("input, button")) return;
      app.selectedNode = node.id;
      setView("graph");
    });
    grid.appendChild(card);
  }
}

function isEditable(value) {
  return value === null || typeof value === "number" || typeof value === "string" || typeof value === "boolean";
}

function editControl(node, card) {
  if (typeof node.value === "boolean") {
    const button = el("button", "cell-input cell-toggle", node.value ? "true" : "false");
    button.type = "button";
    button.setAttribute("aria-label", `Toggle ${node.label}`);
    button.addEventListener("click", () => commitValue(node.label, !node.value));
    return button;
  }
  const input = el("input", "cell-input");
  input.setAttribute("aria-label", `Edit ${node.label}`);
  if (typeof node.value === "string") {
    input.type = "text";
    input.value = node.value;
  } else if (typeof node.value === "number" && !Number.isInteger(node.value)) {
    input.type = "number";
    input.step = "any";
    input.value = String(node.value);
  } else {
    input.type = "number";
    input.step = "1";
    input.value = node.value === null ? "0" : String(node.value);
  }
  input.title = `Set ${node.label}`;
  input.addEventListener("focus", () => {
    app.editing = true;
  });
  input.addEventListener("blur", () => {
    app.editing = false;
    if (app.pendingRefresh) {
      app.pendingRefresh = false;
      scheduleRefresh(60);
    }
  });
  input.addEventListener("change", () => {
    const parsed = parseInputValue(input.value, node.value);
    if (parsed === undefined) {
      toast(`“${input.value}” is not a valid ${typeof node.value === "string" ? "string" : "number"}`, "error");
      input.value = node.value === null ? "" : String(node.value);
      return;
    }
    if (sameValue(parsed, node.value)) return;
    commitValue(node.label, parsed);
  });
  input.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      input.blur();
    } else if (event.key === "Escape") {
      input.value = node.value === null ? "" : String(node.value);
      input.blur();
    }
  });
  return input;
}

function parseInputValue(raw, original) {
  if (typeof original === "string") return raw;
  if (typeof original === "boolean") return raw === "true";
  const number = Number(raw.trim());
  if (!Number.isFinite(number)) return undefined;
  if (typeof original === "number" && Number.isInteger(original)) {
    if (!Number.isInteger(number) || !Number.isSafeInteger(number)) return undefined;
    return number;
  }
  if (original === null) {
    if (!Number.isInteger(number) || !Number.isSafeInteger(number)) return undefined;
    return number;
  }
  return number;
}

function sameValue(left, right) {
  if (typeof left === "number" && typeof right === "number") return Object.is(left, right) || left === right;
  return left === right;
}

async function commitValue(label, value) {
  app.editing = false;
  try {
    const result = await api("/api/commit", "POST", {
      ops: [{ op: "set_value", node: label, value }],
    });
    const report = result.report;
    toast(`${label} → ${valueText(value, 28)} · ${report.recomputed.length} recomputed, ${report.dirty.length} affected`, "info", 1900);
    await refreshState(true);
  } catch (error) {
    toast(`${label}: ${error.message}`, "error", 6000);
    await refreshState(true);
  }
}

function renderActivity() {
  const last = app.state.last_report;
  $("report-kind").textContent = last ? `${last.kind} #${last.seq}` : "—";
  const summary = $("activity-summary");
  clear(summary);
  if (!last) {
    summary.appendChild(el("p", "muted", "No transactions yet. Editing an input is a transaction."));
    clear($("change-list"));
    clear($("recomputed-list"));
    $("change-count").textContent = "0";
    $("recomputed-count").textContent = "0";
    return;
  }
  const counts = [
    ["affected", `${last.dirty.length}`, "amber"],
    ["recomputed", `${last.recomputed.length}`, "teal"],
    ["cache hits", `${last.cache_hits.length}`, "blue"],
    ["ops", `${last.ops}`, ""],
    ["time", humanMicros(last.elapsed_micros), ""],
  ];
  for (const [label, value, tone] of counts) {
    summary.appendChild(el("span", `pill ${tone}`.trim(), `${label} ${value}`));
  }
  const changes = $("change-list");
  clear(changes);
  $("change-count").textContent = String(last.changes.length);
  if (!last.changes.length) {
    changes.appendChild(el("p", "empty", "No values changed."));
  } else {
    for (const change of last.changes.slice(0, 30)) {
      const row = el("div", "change");
      row.appendChild(el("span", "change-name", change.label));
      const values = el("span", "change-values");
      values.appendChild(el("span", null, valueText(change.old, 22)));
      values.appendChild(document.createTextNode(" → "));
      const strong = el("b", null, valueText(change.new, 22));
      values.appendChild(strong);
      row.appendChild(values);
      changes.appendChild(row);
    }
    if (last.changes.length > 30) {
      changes.appendChild(el("p", "empty", `+${last.changes.length - 30} more`));
    }
  }
  const recomputed = $("recomputed-list");
  clear(recomputed);
  $("recomputed-count").textContent = String(last.recomputed.length + last.cache_hits.length);
  const hitSet = new Set(last.cache_hits);
  for (const id of last.recomputed) {
    const node = app.nodeById.get(id);
    if (node) recomputed.appendChild(el("span", "chip", node.label));
  }
  for (const id of last.cache_hits) {
    const node = app.nodeById.get(id);
    if (node) recomputed.appendChild(el("span", "chip hit", `${node.label} · cache`));
  }
  if (!recomputed.childNodes.length) recomputed.appendChild(el("span", "muted", "nothing computed"));
  void hitSet;
}

function renderNotes() {
  const notes = $("demo-notes");
  clear(notes);
  for (const note of app.state.scenario.notes) {
    notes.appendChild(el("p", "note", note));
  }
  if (app.state.cache && app.state.cache.notice) {
    notes.appendChild(el("p", "note", app.state.cache.notice));
  }
}

/* ------------------------------------------------------------------ */
/* graph                                                              */
/* ------------------------------------------------------------------ */

function setView(view) {
  app.view = view;
  document.querySelectorAll(".tab").forEach((tab) => {
    tab.classList.toggle("active", tab.dataset.view === view);
  });
  document.querySelectorAll(".view").forEach((section) => {
    const active = section.id === `view-${view}`;
    section.classList.toggle("active", active);
    section.hidden = !active;
  });
  if (view === "graph") {
    requestAnimationFrame(() => renderGraph());
  } else if (view === "dashboard") {
    renderDashboard();
  } else if (view === "cache") {
    renderCache();
  } else if (view === "queries") {
    renderQueries();
  } else if (view === "timeline") {
    renderTimeline();
  }
}

function computeLayout(nodes) {
  const byId = new Map(nodes.map((node) => [node.id, node]));
  const dependents = new Map();
  const indegree = new Map();
  for (const node of nodes) {
    indegree.set(node.id, 0);
  }
  for (const node of nodes) {
    const uniqueInputs = [...new Set(node.inputs.filter((id) => byId.has(id)))];
    indegree.set(node.id, uniqueInputs.length);
    for (const input of uniqueInputs) {
      if (!dependents.has(input)) dependents.set(input, []);
      dependents.get(input).push(node.id);
    }
  }
  for (const node of nodes) {
    node._children = dependents.get(node.id) || [];
  }
  const ready = nodes.filter((node) => indegree.get(node.id) === 0).map((node) => node.id).sort((a, b) => a - b);
  const levels = new Map();
  for (const id of ready) levels.set(id, 0);
  let index = 0;
  while (index < ready.length) {
    const id = ready[index++];
    const level = levels.get(id) || 0;
    for (const child of dependents.get(id) || []) {
      levels.set(child, Math.max(levels.get(child) || 0, level + 1));
      indegree.set(child, (indegree.get(child) || 0) - 1);
      if (indegree.get(child) === 0) ready.push(child);
    }
  }
  for (const node of nodes) {
    if (!levels.has(node.id)) levels.set(node.id, 0);
  }
  const groups = new Map();
  for (const node of nodes) {
    const level = levels.get(node.id) || 0;
    if (!groups.has(level)) groups.set(level, []);
    groups.get(level).push(node);
  }
  const maxLevel = Math.max(0, ...groups.keys());
  for (const group of groups.values()) group.sort((a, b) => a.label.localeCompare(b.label) || a.id - b.id);
  // deterministic barycenter sweeps
  for (let pass = 0; pass < 2; pass++) {
    for (let level = 1; level <= maxLevel; level++) {
      const group = groups.get(level) || [];
      const above = groups.get(level - 1) || [];
      const aboveIndex = new Map(above.map((node, i) => [node.id, i]));
      group.sort((a, b) => barycenter(a, aboveIndex) - barycenter(b, aboveIndex) || a.label.localeCompare(b.label));
    }
    for (let level = maxLevel - 1; level >= 0; level--) {
      const group = groups.get(level) || [];
      const below = groups.get(level + 1) || [];
      const belowIndex = new Map(below.map((node, i) => [node.id, i]));
      group.sort((a, b) => barycenter(a, belowIndex, true) - barycenter(b, belowIndex, true) || a.label.localeCompare(b.label));
    }
  }
  const positions = new Map();
  const width = 160;
  const height = 60;
  const gapX = 52;
  const gapY = 26;
  let maxRows = 1;
  for (let level = 0; level <= maxLevel; level++) {
    const group = groups.get(level) || [];
    maxRows = Math.max(maxRows, group.length);
    group.forEach((node, row) => {
      positions.set(node.id, {
        x: 38 + level * (width + gapX),
        y: 38 + row * (height + gapY),
      });
    });
  }
  const bounds = {
    x: 0,
    y: 0,
    w: 38 * 2 + (maxLevel + 1) * width + maxLevel * gapX,
    h: 38 * 2 + maxRows * height + (maxRows - 1) * gapY,
  };
  return { positions, bounds, levels };
}

function barycenter(node, indexMap, downstream) {
  const ids = downstream ? (node._children || []) : node.inputs;
  const values = ids.map((id) => indexMap.get(id)).filter((value) => value !== undefined);
  if (!values.length) return Number.MAX_SAFE_INTEGER;
  return values.reduce((sum, value) => sum + value, 0) / values.length;
}

function renderGraph() {
  if (!app.state) return;
  const nodes = app.state.graph.nodes;
  const edges = app.state.graph.edges;
  if (!nodes.length) return;
  const layout = computeLayout(nodes);
  app.graph.positions = layout.positions;
  app.graph.bounds = layout.bounds;
  if (!app.graph.view || app.graph.fitPending) {
    app.graph.view = { ...layout.bounds };
    app.graph.fitPending = false;
    app.graph.zoom = 1;
  }
  const last = app.state.last_report;
  const dirty = new Set(last ? last.dirty.map(Number) : []);
  const hits = new Set(last ? last.cache_hits.map(Number) : []);
  const selected = app.selectedNode;

  const edgeLayer = $("graph-edges");
  const nodeLayer = $("graph-nodes");
  clear(edgeLayer);
  clear(nodeLayer);
  const showLatent = $("toggle-latent").checked;
  const showValues = $("toggle-labels").checked;

  for (const edge of edges) {
    if (edge.kind === "latent" && !showLatent) continue;
    const from = app.graph.positions.get(edge.from);
    const to = app.graph.positions.get(edge.to);
    if (!from || !to) continue;
    const x1 = from.x + 160;
    const y1 = from.y + 30;
    const x2 = to.x;
    const y2 = to.y + 30;
    const mid = Math.max(30, (x2 - x1) / 2);
    const path = svg("path", `edge ${edge.kind}${dirty.has(edge.from) && dirty.has(edge.to) ? " hot" : ""}`, {
      d: `M ${x1} ${y1} C ${x1 + mid} ${y1}, ${x2 - mid} ${y2}, ${x2} ${y2}`,
      "marker-end": dirty.has(edge.from) && dirty.has(edge.to) ? "url(#arrow-hot)" : "url(#arrow)",
    });
    path.dataset.from = String(edge.from);
    path.dataset.to = String(edge.to);
    edgeLayer.appendChild(path);
  }

  for (const node of nodes) {
    const pos = app.graph.positions.get(node.id);
    if (!pos) continue;
    const classes = ["node", node.recipe === "const" ? "input" : "result"];
    if (dirty.has(node.id)) classes.push("affected");
    if (hits.has(node.id)) classes.push("cached");
    if (selected === node.id) classes.push("selected");
    const group = svg("g", classes.join(" "), {
      transform: `translate(${pos.x}, ${pos.y})`,
      tabindex: "0",
      role: "button",
      "aria-label": `${node.label}, ${node.recipe}, ${valueText(node.value, 40)}`,
    });
    group.dataset.id = node.id;
    group.dataset.label = node.label;
    group.dataset.recipe = node.recipe;
    group.appendChild(svg("rect", "node-box", { width: 160, height: 60, rx: 8 }));
    const title = svg("text", "node-title", { x: 11, y: 21 });
    title.textContent = truncate(node.label, 19);
    group.appendChild(title);
    const recipe = svg("text", "node-recipe", { x: 11, y: 36 });
    recipe.textContent = `${node.recipe} · r${node.revision}`;
    group.appendChild(recipe);
    if (showValues) {
      const value = svg("text", "node-value", { x: 11, y: 50 });
      const text = valueText(node.value, 24);
      value.textContent = text;
      if (text.length > 22) value.classList.add("long");
      group.appendChild(value);
    }
    const tooltip = svg("title");
    tooltip.textContent = `${node.label}\nrecipe: ${node.recipe}\nvalue: ${valueText(node.value, 200)}\nid: n${node.id}`;
    group.appendChild(tooltip);
    group.addEventListener("click", (event) => {
      event.stopPropagation();
      app.selectedNode = node.id;
      renderGraph();
      renderInspector();
      $("inspector").scrollIntoView({ block: "nearest", behavior: "smooth" });
    });
    group.addEventListener("keydown", (event) => {
      if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        app.selectedNode = node.id;
        renderGraph();
        renderInspector();
      }
    });
    nodeLayer.appendChild(group);
  }
  applyView();
  filterGraph();
}

function filterGraph() {
  const input = $("graph-search");
  if (!input) return;
  const query = input.value.trim().toLowerCase();
  const dimmed = new Set();
  document.querySelectorAll("#graph-nodes .node").forEach((node) => {
    const haystack = `${node.dataset.label || ""} ${node.dataset.recipe || ""}`.toLowerCase();
    const dim = Boolean(query) && !haystack.includes(query);
    node.classList.toggle("dim", dim);
    if (dim) dimmed.add(node.dataset.id);
  });
  document.querySelectorAll("#graph-edges .edge").forEach((edge) => {
    const dim = dimmed.has(edge.dataset.from) || dimmed.has(edge.dataset.to);
    edge.classList.toggle("dim", dim);
  });
  const hint = $("graph-hint");
  if (hint) {
    if (!query) {
      hint.textContent = "click a node to inspect it";
    } else {
      const matches = document.querySelectorAll("#graph-nodes .node:not(.dim)").length;
      hint.textContent = `${matches} match${matches === 1 ? "" : "es"} · esc to clear`;
    }
  }
}

function truncate(text, size) {
  return text.length > size ? `${text.slice(0, size - 1)}…` : text;
}

function fitGraph(apply = true) {
  const bounds = app.graph.bounds;
  const view = { x: bounds.x, y: bounds.y, w: bounds.w, h: bounds.h };
  app.graph.view = view;
  app.graph.fitPending = false;
  app.graph.zoom = 1;
  if (apply) applyView();
}

function applyView() {
  const view = app.graph.view;
  const svgNode = $("graph-svg");
  if (!view || !svgNode) return;
  svgNode.setAttribute("viewBox", `${view.x} ${view.y} ${view.w} ${view.h}`);
}

function zoomGraph(factor, anchor) {
  const view = app.graph.view;
  if (!view) return;
  const box = $("graph-svg").getBoundingClientRect();
  if (!box.width || !box.height) return;
  const point = anchor || { x: box.width / 2, y: box.height / 2 };
  const unitX = view.x + (point.x / box.width) * view.w;
  const unitY = view.y + (point.y / box.height) * view.h;
  const nextW = clamp(view.w / factor, 220, app.graph.bounds.w * 5);
  const nextH = clamp(view.h / factor, 140, app.graph.bounds.h * 5);
  view.x = unitX - (point.x / box.width) * nextW;
  view.y = unitY - (point.y / box.height) * nextH;
  view.w = nextW;
  view.h = nextH;
  app.graph.zoom = clamp(app.graph.zoom * factor, 0.2, 8);
  applyView();
}

function bindGraphInput() {
  const svgNode = $("graph-svg");
  let drag = null;
  svgNode.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    if (event.target.closest(".node")) return;
    drag = { x: event.clientX, y: event.clientY, view: { ...app.graph.view } };
    svgNode.classList.add("dragging");
    svgNode.setPointerCapture(event.pointerId);
  });
  svgNode.addEventListener("pointermove", (event) => {
    if (!drag) return;
    const box = svgNode.getBoundingClientRect();
    if (!box.width) return;
    const dx = ((event.clientX - drag.x) / box.width) * drag.view.w;
    const dy = ((event.clientY - drag.y) / box.height) * drag.view.h;
    app.graph.view = { ...drag.view, x: drag.view.x - dx, y: drag.view.y - dy };
    applyView();
  });
  svgNode.addEventListener("pointerup", () => {
    drag = null;
    svgNode.classList.remove("dragging");
  });
  svgNode.addEventListener("pointercancel", () => {
    drag = null;
    svgNode.classList.remove("dragging");
  });
  svgNode.addEventListener("wheel", (event) => {
    event.preventDefault();
    const box = svgNode.getBoundingClientRect();
    const anchor = { x: event.clientX - box.left, y: event.clientY - box.top };
    zoomGraph(event.deltaY < 0 ? 1.16 : 1 / 1.16, anchor);
  }, { passive: false });
}

/* ------------------------------------------------------------------ */
/* inspector                                                          */
/* ------------------------------------------------------------------ */

function renderInspector() {
  const body = $("inspector-body");
  const title = $("inspector-title");
  clear(body);
  const node = app.selectedNode !== null ? app.nodeById.get(app.selectedNode) : null;
  if (!node) {
    title.textContent = "Select a node";
    body.appendChild(el("p", "muted", "Every node carries its recipe, values, declared inputs and observed dependencies. Click a node in the graph."));
    return;
  }
  title.textContent = node.label;
  const meta = el("dl");
  addPair(meta, "id", shortId(node.id));
  addPair(meta, "recipe", node.recipe);
  addPair(meta, "state", node.state);
  addPair(meta, "revision", `r${node.revision}`);
  addPair(meta, "evaluations", node.evaluations);
  body.appendChild(meta);

  const valueHead = el("div", "panel-head sub");
  valueHead.appendChild(el("h3", null, "Value"));
  valueHead.appendChild(el("span", "tiny", valueKind(node.value)));
  body.appendChild(valueHead);
  const pretty = el("pre", "inspector-value", JSON.stringify(node.value, null, 2));
  body.appendChild(pretty);

  if (node.recipe === "const" && isEditable(node.value)) {
    const edit = el("div", "inspector-edit");
    const input = el("input");
    input.setAttribute("aria-label", `New value for ${node.label}`);
    if (typeof node.value === "boolean") {
      input.value = String(node.value);
      input.type = "text";
    } else if (typeof node.value === "number" && !Number.isInteger(node.value)) {
      input.type = "number";
      input.step = "any";
      input.value = String(node.value);
    } else if (typeof node.value === "number" || node.value === null) {
      input.type = "number";
      input.step = "1";
      input.value = node.value === null ? "0" : String(node.value);
    } else {
      input.type = "text";
      input.value = node.value;
    }
    const button = el("button", "button accent", "Set value");
    button.type = "button";
    button.addEventListener("click", () => {
      let next;
      if (typeof node.value === "boolean") {
        if (input.value !== "true" && input.value !== "false") {
          toast("boolean input must be true or false", "error");
          return;
        }
        next = input.value === "true";
      } else {
        next = parseInputValue(input.value, node.value);
        if (next === undefined) {
          toast("value does not match the node type", "error");
          return;
        }
      }
      commitValue(node.label, next);
    });
    input.addEventListener("focus", () => {
      app.editing = true;
    });
    input.addEventListener("blur", () => {
      app.editing = false;
      if (app.pendingRefresh) {
        app.pendingRefresh = false;
        scheduleRefresh(60);
      }
    });
    input.addEventListener("keydown", (event) => {
      if (event.key === "Enter") button.click();
    });
    edit.appendChild(input);
    edit.appendChild(button);
    body.appendChild(edit);
  }

  body.appendChild(linkSection("Declared inputs", node.inputs));
  body.appendChild(linkSection("Observed deps", node.deps));
  const formula = el("div", "inspector-section");
  formula.appendChild(el("h3", null, "Semantics"));
  formula.appendChild(el(
    "p",
    "muted",
    node.recipe === "const"
      ? "An input node. Transactions assign its typed value; every observed dependent is invalidated when it changes."
      : "A pure recipe. It records the declared inputs it actually reads; unread inputs are latent and do not invalidate this node."
  ));
  body.appendChild(formula);
}

function addPair(list, key, value) {
  list.appendChild(el("dt", null, key));
  list.appendChild(el("dd", null, String(value)));
}

function linkSection(label, ids) {
  const section = el("div", "inspector-section");
  section.appendChild(el("h3", null, `${label} (${ids.length})`));
  const links = el("div", "node-links");
  if (!ids.length) links.appendChild(el("span", "muted", "none"));
  for (const id of ids) {
    const node = app.nodeById.get(id);
    const button = el("button", "node-link", node ? node.label : shortId(id));
    button.type = "button";
    button.addEventListener("click", () => {
      app.selectedNode = id;
      renderGraph();
      renderInspector();
    });
    links.appendChild(button);
  }
  section.appendChild(links);
  return section;
}

/* ------------------------------------------------------------------ */
/* cache                                                              */
/* ------------------------------------------------------------------ */

function renderCache() {
  if (!app.state) return;
  const stats = $("cache-stats");
  clear(stats);
  const cache = app.state.cache;
  if (!cache || !cache.enabled) {
    stats.appendChild(metric("cache", "disabled", "", "no content store"));
    $("cache-notice").hidden = true;
    clear($("cache-entries"));
    $("cache-empty").hidden = false;
    return;
  }
  const s = cache.stats;
  stats.appendChild(metric("hits", s.hits, "blue", `${s.misses} misses`));
  stats.appendChild(metric("entries", s.entries, "accent", `${humanBytes(s.bytes)} tracked`));
  stats.appendChild(metric("puts", s.puts, "", `${s.evictions} evictions`));
  stats.appendChild(metric("integrity", s.corrupt, s.corrupt ? "accent" : "teal", s.corrupt ? "corrupt entries removed" : "all checks passed"));
  stats.appendChild(metric("rejected", s.rejected, "", `${s.io_errors} io errors`));
  const notice = $("cache-notice");
  if (cache.notice) {
    notice.hidden = false;
    notice.textContent = cache.notice;
  } else {
    notice.hidden = true;
  }
  const body = $("cache-entries");
  clear(body);
  const entries = (cache.entries || []).slice().sort((a, b) => b.last_used - a.last_used);
  if (!entries.length) {
    $("cache-empty").hidden = false;
    return;
  }
  $("cache-empty").hidden = true;
  for (const entry of entries.slice(0, 400)) {
    const row = el("tr");
    row.appendChild(el("td", "mono", entry.short));
    row.lastChild.title = entry.key;
    row.appendChild(el("td", "num", humanBytes(entry.bytes)));
    row.appendChild(el("td", "num", `#${entry.last_used}`));
    row.appendChild(el("td", null, "checksummed"));
    const action = el("td");
    const remove = el("button", "row-remove", "remove");
    remove.type = "button";
    remove.title = entry.key;
    remove.addEventListener("click", async (event) => {
      event.stopPropagation();
      try {
        await api("/api/cache/remove", "POST", { key: entry.key });
        toast(`removed ${entry.short}`);
        await refreshState(true);
      } catch (error) {
        toast(error.message, "error");
      }
    });
    action.appendChild(remove);
    row.appendChild(action);
    body.appendChild(row);
  }
}

/* ------------------------------------------------------------------ */
/* queries                                                            */
/* ------------------------------------------------------------------ */

function renderQueries() {
  if (!app.state) return;
  const grid = $("query-grid");
  clear(grid);
  const queries = app.state.queries || [];
  if (!queries.length) {
    grid.appendChild(el("p", "empty", "No live queries. Add one below."));
  }
  for (const query of queries) {
    const card = el("article", `query-card${query.error ? " error" : ""}`);
    const head = el("div", "query-head");
    head.appendChild(el("span", "query-name", query.name));
    head.appendChild(el("span", "query-kind", query.kind));
    card.appendChild(head);
    card.appendChild(el("div", "query-value", valueText(query.value, 80)));
    if (query.error) card.appendChild(el("span", "query-error", query.error));
    const inputs = el("div", "query-inputs");
    for (const id of query.inputs) {
      const node = app.nodeById.get(id);
      inputs.appendChild(el("span", "chip", node ? node.label : shortId(id)));
    }
    card.appendChild(inputs);
    const meta = el("div", "query-meta");
    meta.appendChild(el("span", null, `${query.recomputations} recomputations`));
    meta.appendChild(el("span", null, `seq ${query.last_updated_seq}`));
    card.appendChild(meta);
    const remove = el("button", "query-remove", "remove query");
    remove.type = "button";
    remove.addEventListener("click", async () => {
      try {
        await api("/api/query/remove", "POST", { id: query.id });
        toast(`removed ${query.name}`);
        await refreshState(true);
      } catch (error) {
        toast(error.message, "error");
      }
    });
    card.appendChild(remove);
    grid.appendChild(card);
  }
  renderQueryInputs();
}

function renderQueryInputs() {
  const holder = $("query-inputs");
  if (!holder) return;
  const selected = new Set(
    [...holder.querySelectorAll("input:checked")].map((input) => Number(input.value))
  );
  clear(holder);
  const nodes = app.state.graph.nodes
    .filter((node) => node.value !== null)
    .sort((a, b) => a.label.localeCompare(b.label));
  for (const node of nodes) {
    const label = el("label");
    const input = el("input");
    input.type = "checkbox";
    input.value = String(node.id);
    if (selected.has(node.id)) input.checked = true;
    label.appendChild(input);
    label.appendChild(document.createTextNode(`${node.label}${node.recipe === "const" ? " · input" : ""}`));
    holder.appendChild(label);
  }
}

/* ------------------------------------------------------------------ */
/* timeline                                                           */
/* ------------------------------------------------------------------ */

function renderTimeline() {
  if (!app.state) return;
  const rows = $("history-rows");
  clear(rows);
  const history = (app.state.history || []).slice().reverse();
  $("history-empty").hidden = history.length > 0;
  for (const item of history) {
    const row = el("tr");
    row.appendChild(el("td", null, `#${item.seq}`));
    row.appendChild(el("td", null, item.kind));
    row.appendChild(el("td", "num", item.ops));
    row.appendChild(el("td", "num", item.dirty));
    row.appendChild(el("td", "num", item.recomputed));
    row.appendChild(el("td", "num", item.cache_hits));
    row.appendChild(el("td", "num", item.changed));
    row.appendChild(el("td", "num", humanMicros(item.elapsed_micros)));
    const trace = el("td", "mono", item.trace_short);
    trace.title = item.trace;
    row.appendChild(trace);
    rows.appendChild(row);
  }
  const detail = $("timeline-detail");
  clear(detail);
  const last = app.state.last_report;
  if (!last) {
    detail.appendChild(el("p", "muted", "No report yet."));
    return;
  }
  detail.appendChild(el("h2", null, `${last.kind} #${last.seq}`));
  const grid = el("div", "detail-grid");
  grid.appendChild(detailBlock("trace", last.trace));
  grid.appendChild(detailBlock("affected", last.dirty.map((id) => (app.nodeById.get(id) || {}).label || shortId(id)).join(", ") || "none"));
  grid.appendChild(detailBlock("recomputed", last.recomputed.map((id) => (app.nodeById.get(id) || {}).label || shortId(id)).join(", ") || "none"));
  grid.appendChild(detailBlock("cache hits", last.cache_hits.map((id) => (app.nodeById.get(id) || {}).label || shortId(id)).join(", ") || "none"));
  grid.appendChild(detailBlock("unchanged", last.unchanged.length ? `${last.unchanged.length} node(s)` : "none"));
  grid.appendChild(detailBlock("elapsed", humanMicros(last.elapsed_micros)));
  detail.appendChild(grid);
}

function detailBlock(label, value) {
  const block = el("div", "detail-block");
  block.appendChild(el("h3", null, label));
  block.appendChild(el("div", "mono", value));
  return block;
}

/* ------------------------------------------------------------------ */
/* actions + events                                                   */
/* ------------------------------------------------------------------ */

async function changeScenario(id) {
  try {
    setEngine("", "switching");
    await api("/api/reset", "POST", { scenario: id });
    app.selectedNode = null;
    app.graph.fitPending = true;
    await refreshState(true);
    toast(`loaded ${app.state ? app.state.scenario.title : id}`);
  } catch (error) {
    toast(error.message, "error");
    await refreshState();
  }
}

async function auditRebuild() {
  const button = $("rebuild-button");
  button.disabled = true;
  try {
    const result = await api("/api/rebuild", "POST", {});
    const report = result.report;
    toast(`audit: ${report.recomputed.length} recomputed, ${report.cache_hits.length} cache hits, ${report.changes.length} value changes`, report.changes.length ? "warn" : "info", 5000);
    await refreshState(true);
  } catch (error) {
    toast(`audit failed: ${error.message}`, "error", 6000);
  } finally {
    button.disabled = false;
  }
}

async function verifyCache() {
  try {
    const result = await api("/api/cache/verify", "POST", {});
    if (!result.ok) {
      toast(result.error || "cache disabled", "warn");
    } else {
      toast(`cache: ${result.checked} checked, ${result.valid} valid, ${result.corrupt} corrupt, ${result.removed} removed`, result.corrupt ? "warn" : "info", 6000);
    }
    await refreshState(true);
  } catch (error) {
    toast(error.message, "error");
  }
}

async function clearCache() {
  if (!window.confirm("Clear every content-addressed cache entry?")) return;
  try {
    const result = await api("/api/cache/clear", "POST", {});
    toast(result.ok ? `cleared ${result.removed} cache entries` : result.error, "info");
    await refreshState(true);
  } catch (error) {
    toast(error.message, "error");
  }
}

async function submitQuery(event) {
  event.preventDefault();
  const name = $("query-name").value.trim();
  const kind = $("query-kind").value;
  const checked = [...$("query-inputs").querySelectorAll("input:checked")].map((input) => Number(input.value));
  if (!name) {
    toast("query needs a name", "error");
    return;
  }
  if (!checked.length) {
    toast("select at least one input", "error");
    return;
  }
  try {
    await api("/api/query", "POST", { name, kind, inputs: checked });
    $("query-name").value = "";
    toast(`added query ${name}`);
    await refreshState(true);
  } catch (error) {
    toast(error.message, "error", 6000);
  }
}

function connectEvents() {
  if (app.source) app.source.close();
  const suffix = app.token ? `?token=${encodeURIComponent(app.token)}` : "";
  let source;
  try {
    source = new EventSource(`/api/events${suffix}`);
  } catch (_) {
    return;
  }
  app.source = source;
  source.addEventListener("open", () => {
    setEngine("live", app.state && app.state.stats.generation ? `live · seq ${app.state.stats.generation}` : "live");
  });
  source.addEventListener("change", (event) => {
    let payload = null;
    try {
      payload = JSON.parse(event.data);
    } catch (_) {
      return;
    }
    if (payload && payload.type === "change") {
      setEngine("live", `commit · seq ${payload.tx_seq}`);
      scheduleRefresh(35);
    }
  });
  source.addEventListener("error", () => {
    if (app.source !== source) return;
    setEngine("error", "reconnecting");
  });
}

function bindUi() {
  document.querySelectorAll(".tab").forEach((tab) => {
    tab.addEventListener("click", () => setView(tab.dataset.view));
  });
  $("scenario-select").addEventListener("change", (event) => changeScenario(event.target.value));
  $("rebuild-button").addEventListener("click", auditRebuild);
  $("copy-trace").addEventListener("click", async () => {
    const trace = app.state && app.state.last_report ? app.state.last_report.trace : "";
    if (!trace) {
      toast("no trace yet", "warn");
      return;
    }
    try {
      await navigator.clipboard.writeText(trace);
      toast("trace copied", "info", 1600);
    } catch (_) {
      toast("clipboard unavailable", "error", 2200);
    }
  });
  $("help-button").addEventListener("click", () => {
    const dialog = $("help-dialog");
    if (typeof dialog.showModal === "function") dialog.showModal();
  });
  $("query-form").addEventListener("submit", submitQuery);
  $("verify-cache").addEventListener("click", verifyCache);
  $("clear-cache").addEventListener("click", clearCache);
  $("zoom-in").addEventListener("click", () => zoomGraph(1.25));
  $("zoom-out").addEventListener("click", () => zoomGraph(0.8));
  $("zoom-fit").addEventListener("click", () => {
    fitGraph();
  });
  $("graph-search").addEventListener("input", filterGraph);
  $("graph-search").addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      event.target.value = "";
      filterGraph();
      event.target.blur();
    }
  });
  $("toggle-latent").addEventListener("change", () => renderGraph());
  $("toggle-labels").addEventListener("change", () => renderGraph());
  bindGraphInput();
  window.addEventListener("keydown", (event) => {
    if (event.key === "?" && !(event.target instanceof HTMLInputElement) && !(event.target instanceof HTMLTextAreaElement)) {
      if (!(event.metaKey || event.ctrlKey)) {
        event.preventDefault();
        const dialog = $("help-dialog");
        if (typeof dialog.showModal === "function") dialog.showModal();
      }
    }
    if (event.key >= "1" && event.key <= "5" && !(event.target instanceof HTMLInputElement) && !(event.target instanceof HTMLSelectElement)) {
      const views = ["dashboard", "graph", "cache", "queries", "timeline"];
      const view = views[Number(event.key) - 1];
      if (view) setView(view);
    }
  });
  // A slow poll is a safety net if SSE is interrupted by a sleeping laptop.
  setInterval(() => {
    if (document.visibilityState === "visible" && !app.inflight && !app.editing) scheduleRefresh(0);
  }, 20000);
}

async function main() {
  bootToken();
  bindUi();
  await refreshState();
  connectEvents();
}

window.addEventListener("DOMContentLoaded", () => {
  main().catch((error) => {
    setEngine("error", "failed");
    toast(`cannot load Weave Studio: ${error.message}`, "error", 10000);
  });
});
