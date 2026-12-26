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
  tabs: byId("tabs"),
  lock: byId("lock"),
  limits: byId("limits"),
  tiles: byId("tiles"),
  drop: byId("drop"),
  shelfFoot: byId("shelf-foot"),
  dragAll: byId("drag-all"),
  clips: byId("clips"),
  noClips: byId("no-clips"),
  clipsOff: byId("clips-off"),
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
/** `sessions` | `shelf` | `clips` */
let view = "sessions";
let shelf = [];
/** Locked, pointing at the notch does nothing; a click opens it. */
let locked = false;
/** Files are over the panel, or on their way to it. */
let receiving = false;
let clips = { enabled: true, items: [] };
/** The clip just copied, which says so for a moment. */
let copied = null;
let limits = [];
/** Pictures of files, by path: asked for once. */
const pictures = new Map();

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
  if (!shelf.length) return;
  // Files waiting: beside the work if there is some, else on their own.
  const files = make("span", "sign", icon("shelf"));
  files.dataset.sign = "files";
  if (signs.length) {
    files.append(String(shelf.length));
    el.what.append(files);
  } else {
    el.who.replaceChildren(files);
    const count = make("span", "sign", String(shelf.length));
    count.dataset.sign = "files";
    el.what.replaceChildren(count);
  }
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
  if (view === "sessions") renderTally(rows);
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
}

function point() {
  const [x, y] = pointer;
  const at = x < 0 ? null : document.elementFromPoint(x, y);
  const under = new Set();
  for (let node = at; node && node !== el.panel; node = node.parentElement) {
    if (node.matches("button, .tile")) under.add(node);
  }
  el.panel.querySelectorAll(".pointed").forEach((node) => {
    if (!under.has(node)) node.classList.remove("pointed");
  });
  under.forEach((node) => node.classList.add("pointed"));
}

function markMore() {
  for (const list of [el.list, el.tiles, el.clips]) {
    const { scrollTop, scrollHeight, clientHeight } = list;
    list.dataset.more = String(scrollTop + clientHeight < scrollHeight - 4);
  }
}

/* ------------------------------------------------------------------- views */

function choose(next) {
  view = next;
  el.panel.querySelectorAll(".view").forEach((node) => {
    node.hidden = node.dataset.view !== view;
  });
  el.tabs.querySelectorAll("button").forEach((button) => {
    button.setAttribute("aria-current", String(button.dataset.view === view));
  });
  if (view === "clips") loadClips();
  render();
}

function render() {
  if (view === "sessions") {
    renderList();
    renderLimits();
  } else if (view === "shelf") renderShelf();
  else renderClips();
  markMore();
  point();
}

/** Draws the view again and lets the shape follow it. */
function redraw() {
  if (el.stage.dataset.showing !== "panel") return;
  render();
  reshape();
}

function renderLock() {
  el.lock.replaceChildren(icon(locked ? "lock" : "unlock"));
  el.lock.setAttribute("aria-pressed", String(locked));
}

function tally(text, kind = "") {
  el.tally.dataset.sign = kind;
  el.tally.textContent = text;
}

/* ------------------------------------------------------------------ limits */

function windowName(minutes) {
  if (minutes === 10080) return "Week";
  if (minutes % 1440 === 0) return `${minutes / 1440} days`;
  return minutes % 60 === 0 ? `${minutes / 60} hours` : `${minutes} min`;
}

function resets(stamp) {
  if (!stamp) return "Already reset";
  const at = new Date(stamp);
  const soon = at.getTime() - Date.now() < 20 * 3600000;
  const day = soon ? "" : `${at.toLocaleDateString("en", { weekday: "short" })} `;
  return `Resets ${day}${at.toLocaleTimeString("en", { hour: "2-digit", minute: "2-digit", hourCycle: "h23" })}`;
}

function meter(entry) {
  const left = Math.round(entry.percentLeft);
  const bar = make("span", "bar", document.createElement("i"));
  bar.firstChild.style.width = `${left}%`;
  const node = make(
    "div",
    "meter",
    make("span", "of", windowName(entry.minutes)),
    make("span", "left", `${left}% left`),
    bar,
    make("span", "resets", resets(entry.resetsAt)),
  );
  node.dataset.low = String(left <= 15);
  return node;
}

function renderLimits() {
  el.limits.hidden = limits.length === 0;
  el.limits.replaceChildren(
    ...limits.map((entry) => {
      const ago = since(entry.asOf);
      const words = make("span", "words", make("span", "what", entry.label));
      if (entry.signedOut) {
        words.append(make("span", "where", "Signed out"));
        const how = make("span", "signin", "Run ", make("code", "", "claude auth login"), " in a terminal to see its limits.");
        return make("div", "limit", window.SAMLU_ICONS.agent(entry.agent), words, how);
      }
      // The numbers are as old as the agent's last answer.
      words.append(make("span", "where", ago === "now" ? "Just now" : `${ago} ago`));
      return make("div", "limit", window.SAMLU_ICONS.agent(entry.agent), words, ...entry.windows.map(meter));
    }),
  );
}

async function loadLimits() {
  if (!window.__TAURI__) return;
  limits = (await invoke("notch_limits").catch(() => null)) || [];
  redraw();
}

/* ------------------------------------------------------------------- shelf */

async function picture(path, holder) {
  if (!pictures.has(path)) {
    pictures.set(path, invoke("launcher_picture", { path, large: false }).catch(() => null));
  }
  const found = await pictures.get(path);
  if (!found) return;
  const image = document.createElement("img");
  image.src = found.url;
  image.alt = "";
  image.draggable = false;
  holder.replaceChildren(image);
}

function tile(item) {
  const face = make("span", "face", icon(item.folder ? "projects" : "file"));
  if (!item.folder) picture(item.path, face);
  const remove = make("button", "remove", icon("close"));
  remove.type = "button";
  remove.setAttribute("aria-label", `Take ${item.name} off the shelf`);
  remove.addEventListener("click", () => invoke("notch_shelf_remove", { ids: [item.id] }));
  // Long names keep their end, where the type is.
  const cut = Math.max(0, item.name.length - 7);
  const name = make("span", "name", make("span", "", item.name.slice(0, cut)), make("span", "", item.name.slice(cut)));
  const node = make("div", "tile", face, name, remove);
  node.title = item.name;
  carry(node, () => [item.id], () => openFile(item));
  return node;
}

function renderShelf() {
  const { length } = shelf;
  tally(length ? `${length} file${length === 1 ? "" : "s"}` : "Shelf");
  el.tiles.replaceChildren(...shelf.map(tile));
  el.tiles.hidden = length === 0;
  el.drop.hidden = length > 0 && !receiving;
  el.drop.dataset.receiving = String(receiving);
  el.shelfFoot.hidden = length === 0 || receiving;
  el.dragAll.hidden = length < 2;
}

function setShelf(next) {
  shelf = Array.isArray(next) ? next : [];
  receiving = false;
  if (el.stage.dataset.showing === "ears") {
    renderWings();
    reshape();
  }
  if (view === "shelf") redraw();
}

function setReceiving(next) {
  receiving = Boolean(next);
  if (el.stage.dataset.showing !== "panel") return;
  if (receiving && view !== "shelf") {
    choose("shelf");
    reshape();
  } else if (view === "shelf") redraw();
}

/** Lets files be dragged out by `node`. The page only notices the drag; the
 * system does the rest, so other apps get real files. */
function carry(node, ids, click) {
  node.addEventListener("pointerdown", (down) => {
    if (down.button !== 0 || down.target.closest(".remove")) return;
    let started = false;
    const move = (event) => {
      if (started || Math.hypot(event.clientX - down.clientX, event.clientY - down.clientY) < 4) return;
      started = true;
      stop();
      invoke("notch_shelf_drag", { ids: ids() }).catch(() => {});
    };
    const up = () => {
      stop();
      click?.();
    };
    const stop = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  });
}

async function openFile(item) {
  try {
    await invoke("notch_shelf_open", { id: item.id });
  } catch (error) {
    showNote(typeof error === "string" ? error : "Couldn't open that file");
  }
}

/* --------------------------------------------------------------- clipboard */

function clipRow(clip) {
  const kind = clip.files ? "file" : /^https?:\/\/\S+$/.test(clip.title) ? "link" : "content";
  const done = copied === clip.id;
  const button = make(
    "button",
    "copied",
    icon(kind),
    make("span", "what", clip.title),
    make("span", "state", ...(done ? [icon("check"), "Copied"] : [since(clip.at)])),
  );
  button.type = "button";
  button.dataset.done = String(done);
  button.addEventListener("click", () => copyClip(clip));
  const row = make("li", "", button);
  if (clip.files && !done) {
    const hold = make("button", "hold", icon("shelf"));
    hold.type = "button";
    hold.setAttribute("aria-label", `Put ${clip.title} on the shelf`);
    hold.addEventListener("click", async () => {
      await invoke("notch_clip_hold", { id: clip.id });
      choose("shelf");
      reshape();
    });
    row.append(hold);
  }
  return row;
}

function renderClips() {
  const { enabled, items } = clips;
  const scroll = el.clips.scrollTop;
  tally("Clipboard");
  el.clips.replaceChildren(...items.map(clipRow));
  el.clips.hidden = items.length === 0;
  el.noClips.hidden = !enabled || items.length > 0;
  el.clipsOff.hidden = enabled;
  el.clips.scrollTop = scroll;
}

async function loadClips() {
  if (!window.__TAURI__) return;
  clips = (await invoke("notch_clips").catch(() => null)) || clips;
  if (view === "clips") redraw();
}

async function copyClip(clip) {
  try {
    await invoke("notch_clip_copy", { id: clip.id });
  } catch (error) {
    showNote(typeof error === "string" ? error : "Couldn't copy that");
    return;
  }
  copied = clip.id;
  redraw();
  setTimeout(() => {
    if (copied !== clip.id) return;
    copied = null;
    if (view === "clips") redraw();
  }, 1400);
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
  [...el.panel.querySelectorAll(".view:not([hidden]) :is(li, .nothing, .tile, .drop, .limit)")].slice(0, 9).forEach((node, index) => {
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

/** The view worth opening on: the shelf for files coming in, or when only it
 * has something. */
function first() {
  if (receiving) return "shelf";
  const active = sessions.some((session) => standing(session) !== "idle");
  return shelf.length && !active ? "shelf" : "sessions";
}

function show(shown) {
  const { stage } = el;
  const before = stage.dataset.showing;
  const wasAttached = stage.dataset.attached;
  place = { width: shown.notchWidth, height: shown.notchHeight };
  stage.style.setProperty("--notch", `${place.width}px`);
  stage.style.setProperty("--neck", `${place.height}px`);
  stage.style.setProperty("--strip", `${place.height || PLAIN_STRIP}px`);
  stage.dataset.attached = String(shown.attached);
  if (Array.isArray(shown.sessions)) sessions = shown.sessions;
  if (Array.isArray(shown.shelf)) shelf = shown.shelf;
  locked = Boolean(shown.locked);
  renderLock();
  finished = new Set(shown.finished || []);
  // From nothing it grows out of the housing, whose size it takes first.
  if (before === "none" && shown.attached) reshape(true);
  // A second piece of news right after the first plays its own animation.
  if (before === "moment" && shown.showing === "moment") {
    stage.dataset.showing = "ears";
    stage.offsetWidth;
  }
  stage.dataset.showing = shown.showing;

  if (shown.showing === "moment" && shown.moment) renderMoment(shown.moment);
  else renderWings();
  if (shown.showing === "panel") {
    const opening = before !== "panel";
    if (opening) {
      stopAll();
      copied = null;
      receiving = Boolean(shown.receiving);
      choose(first());
      for (const list of [el.list, el.tiles, el.clips]) list.scrollTop = 0;
      loadLimits();
      arrive();
    } else render();
  }
  reshape(!shown.attached && (before === "none" || wasAttached === "true"));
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
  if (showing === "panel") render();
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

for (const list of [el.list, el.tiles, el.clips]) {
  list.addEventListener(
    "scroll",
    () => {
      markMore();
      point();
    },
    { passive: true },
  );
}
el.tabs.addEventListener("click", (event) => {
  const next = event.target.closest("button")?.dataset.view;
  if (!next || next === view) return;
  choose(next);
  reshape();
});
el.lock.addEventListener("click", () => {
  locked = !locked;
  renderLock();
  invoke("notch_lock", { locked }).catch(() => {});
  showNote(locked ? "Locked. Click the notch to open it." : "Unlocked. It opens when you point at it.");
});
carry(el.dragAll, () => shelf.map((item) => item.id));
byId("clear-shelf").addEventListener("click", () => invoke("notch_shelf_remove", { ids: shelf.map((item) => item.id) }));
byId("clips-on").addEventListener("click", async () => {
  await invoke("notch_clips_enable");
  loadClips();
});
document.addEventListener("contextmenu", (event) => event.preventDefault());

// "3 min" goes on counting while the panel is being read.
setInterval(() => {
  if (el.stage.dataset.showing === "panel" && !receiving) render();
}, 30000);

async function start() {
  await listen("notch://show", ({ payload }) => show(payload));
  await listen("notch://hide", hide);
  await listen("notch://shelf", ({ payload }) => setShelf(payload));
  await listen("notch://receiving", ({ payload }) => setReceiving(payload));
  await listen("notch://limits", ({ payload }) => {
    limits = payload;
    redraw();
  });
  await listen("notch://note", ({ payload }) => showNote(payload));
  await listen("notch://pointer", ({ payload }) => {
    pointer = payload;
    point();
  });
  await listen("agents://sessions", ({ payload }) => setSessions(payload));
  await invoke("notch_ready");
}

/** `notch.html?demo=panel|ears|moment|empty|shelf|receiving|clips|off|files[&floating][&quiet]` draws the page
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
  const files = ["Contract signed.pdf", "IMG_0917.JPG", "Invoice 2026-12 final version.xlsx", "brand assets", "talk.mov"].map(
    (name, index) => ({ id: String(index), name, path: name, folder: !name.includes(".") }),
  );
  limits = [
    {
      agent: "claude-code",
      label: "Claude",
      asOf: at(0),
      signedOut: query.has("signedout"),
      windows: [
        { minutes: 300, percentLeft: 80, resetsAt: at(-106) },
        { minutes: 10080, percentLeft: 70, resetsAt: at(-7000) },
      ],
    },
    {
      agent: "codex",
      label: "Codex",
      asOf: at(12),
      windows: [
        { minutes: 300, percentLeft: 81, resetsAt: at(-140) },
        { minutes: 10080, percentLeft: 12, resetsAt: at(-3000) },
      ],
    },
  ];
  const clip = (id, title, count, minutes) => ({ id, title, files: count, at: at(minutes) });
  clips = {
    enabled: kind !== "off",
    items: kind === "off" ? [] : [
      clip("a", "https://samlu.samreshan.com.np", 0, 0),
      clip("b", "Contract signed.pdf, IMG_0917.JPG", 2, 6),
      clip("c", "Let's meet on Friday at four, and bring the two printed copies if you can", 0, 44),
      clip("d", "pnpm install --frozen-lockfile", 0, 180),
    ],
  };
  const view = (showing, chosen, done = [], more = {}) =>
    show({
      showing,
      notchWidth: 209,
      notchHeight: floating ? 0 : 38,
      attached: !floating,
      sessions: chosen,
      finished: done.map(keyOf),
      moment: { agent: "codex", title: list[3].name.split(" for ")[0] },
      locked: query.has("locked"),
      ...more,
    });
  const quiet = list.slice(1, 3);
  const steps = {
    ears: () => view("ears", query.has("quiet") ? quiet : list, query.has("quiet") ? [] : [list[3]]),
    moment: () => view("moment", quiet),
    panel: () => view("panel", list, [list[3]]),
    empty: () => view("panel", []),
    files: () => view("ears", query.has("quiet") ? quiet : [], [], { shelf: files }),
    shelf: () => view("panel", [], [], { shelf: files }),
    receiving: () => view("panel", [], [], { shelf: query.has("quiet") ? files : [], receiving: true }),
    clips: () => {
      view("panel", list);
      choose("clips");
      reshape();
    },
    off: () => steps.clips(),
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
