/* The Samlu icon set, and the only place Samlu's icons are drawn.
 *
 * Every icon is built from the mark's own pieces on a 16-unit grid: square
 * joins and cut ends, one quarter-round corner, and one small solid square,
 * the mark's "foot". Marks too small to hold a foot (check, close, chevrons)
 * keep the square joins alone.
 *
 * Pages name an icon and never draw one:
 *   <i data-icon="agents"></i>      in markup, replaced when this file loads
 *   SAMLU_ICONS.svg("agents")       in scripts, as markup
 *   SAMLU_ICONS.agent("codex")      an agent's own logo, as an element
 * A test (src-tauri/src/icon_set.rs) fails when a page draws its own.
 *
 * Shapes set their own fill, caps and joins, and take colour and weight from
 * the page, so the icon follows its surroundings but always looks like one
 * of the set. */
(() => {
  /** An open shape. */
  const line = (d, more = "") => `<path d="${d}" fill="none" stroke-linecap="butt" stroke-linejoin="miter" ${more}/>`;
  /** A box with the mark's quarter-round corner at its top left. */
  const box = (x, y, w, h, r) => line(`M${x} ${y + h}V${y + r}a${r} ${r} 0 0 1 ${r}-${r}H${x + w}V${y + h}Z`);
  /** The solid square. Drawn as a stroke so it can follow the line colour. */
  const foot = (x, y, size = 3) =>
    `<path class="foot" d="M${x} ${y + size / 2}h${size}" fill="none" stroke-linecap="butt" stroke-width="${size}"/>`;
  /** Marks shown at 9 to 12 points need more weight to read. */
  const small = (d, more = "") => line(d, `stroke-width="2.3" ${more}`);

  const SHIELD = "M2.75 2.5h10.5V8c0 3.1-2 4.9-5.25 6.25C4.75 12.9 2.75 11.1 2.75 8Z";

  const ICONS = {
    /* places */
    general: line("M2 5h5M12 5h2M2 11h2M9 11h5") + line("M5 9.25h3v3.5H5Z") + foot(8, 3.5),
    agents: box(2, 2, 7, 7, 4.5) + line("M9 5.5h3.75v4") + foot(11.25, 10.5),
    voice: line("M2.75 6v4M6 3.25v9.5M9.25 1.75v8M12.75 5v6") + foot(7.75, 11.25),
    launcher: box(2, 2, 8.5, 8.5, 5) + line("m10.5 10.5 2 2") + foot(11.5, 11.5),
    projects: line("M2 13V6a3 3 0 0 1 3-3h2.25l1.5 2H14v8Z") + foot(9.25, 8.25),
    about: box(2, 2, 12, 12, 5) + line("M8 7.25v4.25") + foot(7, 4.25, 2),

    /* things */
    app: box(2, 2, 12, 12, 5) + foot(9, 9),
    window: box(2, 3, 12, 10, 4) + line("M2.75 6.75H14") + foot(9.5, 8.5),
    file: line("M3 14V6a4 4 0 0 1 4-4h6v12Z") + foot(8, 9),
    content: line("M3 14V6a4 4 0 0 1 4-4h6v12Z") + line("M5.75 7h4.5M5.75 10.5h1.5") + foot(8.25, 9),
    picture: box(2, 3, 12, 10, 4) + line("m2.75 12 3.5-4 2.5 2.75L10.25 9l3 3.25") + foot(9.5, 5, 2.25),
    shelf: line("M2 7.5V10.5a3.5 3.5 0 0 0 3.5 3.5H14V7.5") + foot(6.5, 4),
    clipboard: line("M3 14V6.5a3 3 0 0 1 3-3h7V14Z") + foot(6.75, 1.75),
    copy: box(5.75, 5.75, 8.25, 8.25, 3.5) + line("M10.5 2.25H5.25a3 3 0 0 0-3 3v5.25"),
    snippet: line("M5 3.25 1.75 8 5 12.75M11 3.25 14.25 8 11 12.75") + foot(6.5, 6.5),
    terminal: box(2, 3, 12, 10, 4) + line("m4.75 6.75 2 1.6-2 1.6") + foot(8.75, 8.25, 2.25),
    link: line("M6.5 4.25h-1a3.75 3.75 0 0 0 0 7.5h1M9.5 4.25h1a3.75 3.75 0 0 1 0 7.5h-1") + foot(6.5, 6.5),
    colors: line("M2 7.5a5.5 5.5 0 0 1 5.5-5.5v5.5ZM8.5 8.5H14V14H8.5Z") + foot(9.75, 3.25) + foot(3.25, 9.75),
    microphone: box(5.5, 1.75, 5, 7.5, 2.5) + line("M2.75 7.25V8a5.25 5.25 0 0 0 10.5 0v-.75") + foot(6.75, 13, 2.5),
    lock: box(3, 7, 10, 7, 3) + line("M5.25 7V4.75a2.75 2.75 0 0 1 5.5 0V7") + foot(6.75, 9, 2.5),
    unlock: box(3, 7, 10, 7, 3) + line("M5.25 7V4.75a2.75 2.75 0 0 1 5.5 0") + foot(6.75, 9, 2.5),
    shield: line(SHIELD) + line("m5.25 7.25 2.1 2.1 3.6-4"),

    /* doing */
    list: line("M6.5 3.75H14M6.5 8H14M6.5 12.25H14M2 3.75h2.5M2 8h2.5") + foot(1.75, 10.75),
    pulse: line("M1.75 8H4.5l2-4.75 3 9.5L11 8") + foot(11.5, 6.5),
    play: line("M4 13.25V2.75L13 8Z"),
    update: line("M13 8a5 5 0 1 1-5-5h2.5") + foot(10.5, 1.5),
    external: line("M6 3h7v7M13 3 6 10") + foot(2, 11),
    finished: line("M5.5 3.75h6.75v6.75M12.25 3.75 6 10") + foot(2.75, 10.25),
    alert: box(2, 2, 12, 12, 5) + line("M8 4.75v4.5") + foot(7, 10.25, 2),

    /* small marks */
    check: small("m2.5 8.25 3.6 3.6 7.4-8", 'pathLength="12"'),
    close: small("m3.5 3.5 9 9M12.5 3.5l-9 9"),
    previous: small("M10.25 3 5.25 8l5 5"),
    next: small("m5.75 3 5 5-5 5"),
    choose: small("m4.5 6 3.5-3.5L11.5 6M4.5 10 8 13.5 11.5 10"),
    spark: '<path d="M8 0 9.75 6.25 16 8 9.75 9.75 8 16 6.25 9.75 0 8 6.25 6.25Z" stroke="none"/>',
  };

  /* Other companies' logos, as they ship them. They say whose session or
   * alert it is, and are never redrawn, recoloured or used as decoration. */
  const LOGOS = { "claude-code": "claude.png", claude: "claude.png", codex: "codex.png" };
  const home = new URL("logos/", document.currentScript.src);

  /** Markup for an icon. An unknown name is a mistake worth seeing. */
  function svg(name, className = "") {
    const body = ICONS[name];
    if (!body) {
      console.error(`[icons] there is no icon called "${name}"`);
      return "";
    }
    const classes = `samlu-icon${className ? ` ${className}` : ""}`;
    return `<svg class="${classes}" viewBox="0 0 16 16" aria-hidden="true">${body}</svg>`;
  }

  /** An agent's logo, or Samlu's terminal icon for one without. */
  function agent(id) {
    const holder = document.createElement("span");
    holder.className = "agent-logo";
    holder.setAttribute("aria-hidden", "true");
    const logo = LOGOS[id];
    if (logo) {
      const image = document.createElement("img");
      image.src = new URL(logo, home).href;
      image.alt = "";
      image.draggable = false;
      holder.append(image);
    } else {
      holder.classList.add("plain");
      holder.innerHTML = svg("terminal");
    }
    return holder;
  }

  /** Swaps every `<i data-icon>` under `root` for its icon, keeping the
   * element's class and id. `data-part` names the icon's first shape, for
   * scripts that animate it. */
  function fill(root = document) {
    root.querySelectorAll("i[data-icon]").forEach((slot) => {
      const holder = document.createElement("template");
      holder.innerHTML = svg(slot.dataset.icon, slot.className);
      const icon = holder.content.firstElementChild;
      if (!icon) return;
      if (slot.id) icon.id = slot.id;
      if (slot.dataset.part) icon.firstElementChild.id = slot.dataset.part;
      if (slot.dataset.size) {
        icon.setAttribute("width", slot.dataset.size);
        icon.setAttribute("height", slot.dataset.size);
      }
      slot.replaceWith(icon);
    });
  }

  window.SAMLU_ICONS = Object.freeze({ svg, agent, fill, names: Object.keys(ICONS) });
  fill();
})();
