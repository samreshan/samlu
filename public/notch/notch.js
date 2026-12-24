const invoke = window.__TAURI__?.core?.invoke || (async () => null);
const listen = window.__TAURI__?.event?.listen || (async () => () => {});

const byId = (id) => document.getElementById(id);
const el = {
  stage: byId("stage"),
  shell: byId("shell"),
  wings: byId("wings"),
  who: byId("wing-who"),
  what: byId("wing-what"),
  moment: byId("moment"),
  panel: byId("panel"),
  tally: byId("tally"),
  list: byId("list"),
  nothing: byId("nothing"),
  note: byId("note"),
};

const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)");
const OUT = "cubic-bezier(0.23, 1, 0.32, 1)";
/** How far the shape drops when something finishes. */
const DROP = 32;
/** The heading's row where there is no housing to sit beside. */
const PLAIN_STRIP = 40;

let sessions = [];
/** Sessions that finished and have not been looked at, as keys. */
let finished = new Set();
let place = { width: 200, height: 38 };
let animations = [];
let noteTimer = null;
/** Where the native side says the pointer is; the page is not told itself. */
let pointer = [-1, -1];

/* ----------------------------------------------------------------- content */

/** "3 min", as short as a row allows. */
function since(stamp) {
  const minutes = Math.floor(Math.max(0, Date.now() - new Date(stamp).getTime()) / 60000);
  if (!Number.isFinite(minutes)) return "";
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.floor(minutes / 60);
  return hours < 24 ? `${hours} h` : `${Math.floor(hours / 24)} d`;
}

function make(tag, className, ...children) {
  const node = document.createElement(tag);
  node.className = className;
  node.append(...children);
  return node;
}

const keyOf = (session) => `${session.agent}|${session.sessionId}`;

/** What a session is to the person looking: `waiting`, `done` (finished and
 * not yet looked at), `working` or `idle`. */
function standing(session) {
  if (session.state === "idle" && finished.has(keyOf(session))) return "done";
  return session.state;
}

const ORDER = ["waiting", "done", "working", "idle"];

function sorted() {
  return sessions
    .map((session, index) => ({ session, index, state: standing(session) }))
    .sort((a, b) => ORDER.indexOf(a.state) - ORDER.indexOf(b.state) || a.index - b.index);
}

const work = () => make("span", "work", ...[1, 2, 3, 4].map(() => document.createElement("i")));

function icon(name) {
  const holder = document.createElement("template");
  holder.innerHTML = window.SAMLU_ICONS.svg(name);
  return holder.content.firstElementChild;
}

function stateLabel(session, state) {
  const ago = since(session.lastEventAt);
  if (state === "waiting") return ["Needs you"];
  if (state === "done") return [icon("check"), "Done"];
  if (state === "working") return [work(), ago === "now" || !ago ? "Working" : ago];
  return [ago === "now" ? "Just now" : ago];
}

const SPOKEN = { waiting: "needs you", done: "finished", working: "working", idle: "idle" };

function row({ session, state }) {
  // A session with a name leads with it; one without leads with its folder.
  const title = session.name || session.projectLabel;
  const detail =
    session.name && state !== "idle"
      ? `${session.projectLabel} · ${session.agentLabel}`
      : session.name
        ? session.projectLabel
        : session.agentLabel;
  const button = make(
    "button",
    "session",
    window.SAMLU_ICONS.agent(session.agent),
    make("span", "words", make("span", "what", title), make("span", "where", detail)),
    make("span", "state", ...stateLabel(session, state)),
  );
  button.type = "button";
  button.dataset.state = state;
  button.dataset.key = keyOf(session);
  button.setAttribute("aria-label", `${title}, ${session.agentLabel}, ${SPOKEN[state] || ""}`);
  button.addEventListener("click", () => open(session));
  return make("li", "", button);
}

function renderTally(rows) {
  const count = (state) => rows.filter((entry) => entry.state === state).length;
  const [sign, label] = count("waiting")
    ? ["waiting", `${count("waiting")} need${count("waiting") === 1 ? "s" : ""} you`]
    : count("working")
      ? ["working", `${count("working")} working`]
      : ["", rows.length ? "All quiet" : ""];
  el.tally.dataset.sign = sign;
  el.tally.textContent = label;
}

function sign(kind, count) {
  const mark = { waiting: () => make("i", "dot"), done: () => icon("check"), working: work }[kind]();
  const node = make("span", "sign", mark, ...(count > 1 ? [String(count)] : []));
  node.dataset.sign = kind;
  return node;
}

/** Left of the camera: who. Right of it: what, and how many. */
function renderWings() {
  const active = sorted().filter((entry) => entry.state !== "idle");
  const agents = [...new Set(active.map((entry) => entry.session.agent))].slice(0, 2);
  el.who.replaceChildren(...agents.map((agent) => window.SAMLU_ICONS.agent(agent)));
  const signs = ["waiting", "done", "working"]
    .map((kind) => [kind, active.filter((entry) => entry.state === kind).length])
    .filter(([, count]) => count);
  el.what.replaceChildren(...signs.map(([kind, count]) => sign(kind, count)));
}

function renderMoment({ agent, title }) {
  el.who.replaceChildren(window.SAMLU_ICONS.agent(agent));
  el.what.replaceChildren(sign("done", 1));
  el.moment.replaceChildren(make("strong", "", title), make("span", "", "Done"));
}

function renderList() {
  const focused = document.activeElement?.dataset?.key;
  const scroll = el.list.scrollTop;
  const rows = sorted();
  renderTally(rows);
  const items = rows.map(row);
  const firstIdle = rows.findIndex((entry) => entry.state === "idle");
  if (firstIdle > 0) items[firstIdle].classList.add("rest");
  el.list.replaceChildren(...items);
  el.list.hidden = rows.length === 0;
  el.nothing.hidden = rows.length > 0;
  el.list.scrollTop = scroll;
  if (focused) {
    [...el.list.querySelectorAll("button")].find((button) => button.dataset.key === focused)?.focus();
  }
  markMore();
  point();
}

function point() {
  const [x, y] = pointer;
  const under = x < 0 ? null : document.elementFromPoint(x, y)?.closest(".session");
  el.list.querySelector(".pointed")?.classList.toggle("pointed", false);
  under?.classList.add("pointed");
}

function markMore() {
  const { scrollTop, scrollHeight, clientHeight } = el.list;
  el.list.dataset.more = String(scrollTop + clientHeight < scrollHeight - 4);
}

/* ------------------------------------------------------------------- shape */

const attached = () => el.stage.dataset.attached === "true";

/** The size of the shape for what it is showing. */
function shape() {
  const { width, height } = place;
  // Both wings are as wide as the wider one, so the camera stays centred.
  const wing = Math.ceil(Math.max(el.who.offsetWidth, el.what.offsetWidth));
  switch (el.stage.dataset.showing) {
    case "ears":
      return [width + wing * 2, height];
    case "moment": {
      const words = Math.ceil(el.moment.offsetWidth);
      return attached()
        ? [Math.max(width + wing * 2, words), height + DROP]
        : [words + wing * 2, 44];
    }
    case "panel":
      return [el.panel.offsetWidth, el.panel.offsetHeight];
    default:
      return attached() ? [width, height] : null;
  }
}

let drawn = [0, 0];

/** Grows or shrinks the shape, and tells the native side what is drawn, so
 * the pointer finds it and clicks beside it pass through. */
function reshape(instantly = false) {
  const next = shape();
  if (!next) return;
  const [width, height] = next;
  el.stage.dataset.shrinking = String(width * height < drawn[0] * drawn[1]);
  drawn = next;
  if (instantly) el.shell.style.transition = "none";
  el.shell.style.width = `${width}px`;
  el.shell.style.height = `${height}px`;
  if (instantly) {
    el.shell.offsetWidth; // applies the size before transitions return
    el.shell.style.transition = "";
  }
  invoke("notch_body", { width, height }).catch(() => {});
}

function stopAll() {
  animations.forEach((animation) => animation.cancel());
  animations = [];
}

/** Rows follow the shape down, one just after the other. */
function arrive() {
  if (reducedMotion.matches) return;
  [...el.panel.querySelectorAll("li, .nothing")].slice(0, 9).forEach((node, index) => {
    animations.push(
      node.animate(
        [
          { opacity: 0, transform: "translateY(-8px)" },
          { opacity: 1, transform: "none" },
        ],
        { duration: 260, delay: 60 + index * 20, easing: OUT, fill: "backwards" },
      ),
    );
  });
}

/* ------------------------------------------------------------------ native */

function show(view) {
  const { stage } = el;
  const before = stage.dataset.showing;
  const wasAttached = stage.dataset.attached;
  place = { width: view.notchWidth, height: view.notchHeight };
  stage.style.setProperty("--notch", `${place.width}px`);
  stage.style.setProperty("--neck", `${place.height}px`);
  stage.style.setProperty("--strip", `${place.height || PLAIN_STRIP}px`);
  stage.dataset.attached = String(view.attached);
  if (Array.isArray(view.sessions)) sessions = view.sessions;
  finished = new Set(view.finished || []);
  // From nothing it grows out of the housing, whose size it takes first.
  if (before === "none" && view.attached) reshape(true);
  // A second piece of news right after the first plays its own animation.
  if (before === "moment" && view.showing === "moment") {
    stage.dataset.showing = "ears";
    stage.offsetWidth;
  }
  stage.dataset.showing = view.showing;

  if (view.showing === "moment" && view.moment) renderMoment(view.moment);
  else renderWings();
  if (view.showing === "panel") {
    const opening = before !== "panel";
    if (opening) {
      stopAll();
      el.list.scrollTop = 0;
    }
    renderList();
    if (opening) arrive();
  }
  reshape(!view.attached && (before === "none" || wasAttached === "true"));
}

function hide() {
  stopAll();
  pointer = [-1, -1];
  el.stage.dataset.showing = "none";
  reshape();
}

function setSessions(next) {
  if (!Array.isArray(next)) return;
  sessions = next;
  const { showing } = el.stage.dataset;
  if (showing === "panel") renderList();
  else if (showing === "ears") renderWings();
  if (showing === "panel" || showing === "ears") reshape();
}

function showNote(message) {
  clearTimeout(noteTimer);
  el.note.textContent = message;
  el.note.hidden = false;
  reshape();
  noteTimer = setTimeout(() => {
    el.note.hidden = true;
    reshape();
  }, 2600);
}

async function open(session) {
  try {
    await invoke("notch_open_session", { agent: session.agent, sessionId: session.sessionId });
  } catch (error) {
    showNote(typeof error === "string" ? error : "Couldn't find this session");
  }
}

el.list.addEventListener(
  "scroll",
  () => {
    markMore();
    point();
  },
  { passive: true },
);
document.addEventListener("contextmenu", (event) => event.preventDefault());

// "3 min" goes on counting while the panel is being read.
setInterval(() => {
  if (el.stage.dataset.showing === "panel") renderList();
}, 30000);

async function start() {
  await listen("notch://show", ({ payload }) => show(payload));
  await listen("notch://hide", hide);
  await listen("notch://pointer", ({ payload }) => {
    pointer = payload;
    point();
  });
  await listen("agents://sessions", ({ payload }) => setSessions(payload));
  await invoke("notch_ready");
}

/** `notch.html?demo=panel|ears|moment|empty[&floating][&quiet]` draws the page
 * in a browser; `demo=tour` goes through all of it. */
function demo(kind, query) {
  const at = (minutes) => new Date(Date.now() - minutes * 60000).toISOString();
  const session = (agent, agentLabel, name, projectLabel, state, minutes) => ({
    agent, agentLabel, name, projectLabel, state, sessionId: name || projectLabel, lastEventAt: at(minutes),
  });
  const list = [
    session("claude-code", "Claude Code", "Rebuild the checkout flow", "storefront", "waiting", 1),
    session("claude-code", "Claude Code", "Notch, icons and picture find", "samlu", "working", 4),
    session("codex", "Codex", "Fix the flaky upload test", "api", "working", 0),
    session("codex", "Codex", "Write the release notes for the autumn update, every platform", "website", "idle", 0),
    session("gemini-cli", "Gemini CLI", null, "notes", "idle", 95),
    session("claude-code", "Claude Code", "Plan the data migration", "warehouse", "idle", 1500),
    session("claude-code", "Claude Code", "Tidy the docs", "handbook", "idle", 3000),
  ];
  const floating = query.has("floating");
  const view = (showing, chosen, done = []) =>
    show({
      showing,
      notchWidth: 209,
      notchHeight: floating ? 0 : 38,
      attached: !floating,
      sessions: chosen,
      finished: done.map(keyOf),
      moment: { agent: "codex", title: list[3].name.split(" for ")[0] },
    });
  const quiet = list.slice(1, 3);
  const steps = {
    ears: () => view("ears", query.has("quiet") ? quiet : list, query.has("quiet") ? [] : [list[3]]),
    moment: () => view("moment", quiet),
    panel: () => view("panel", list, [list[3]]),
    empty: () => view("panel", []),
  };
  if (steps[kind]) return steps[kind]();
  const tour = [() => view("ears", quiet), steps.moment, () => view("ears", list.slice(1, 4), [list[3]]), steps.panel, hide];
  let step = 0;
  const next = () => {
    tour[step++ % tour.length]();
    setTimeout(next, 2600);
  };
  next();
}

const query = new URLSearchParams(window.location.search);
if (query.has("demo") && !window.__TAURI__) demo(query.get("demo"), query);
else start().catch(console.error);
