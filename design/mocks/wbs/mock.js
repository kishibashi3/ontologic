// URL と操作を再現する静的モック用。データの読み書きは行わない。
const app = document.querySelector("#app");
const panel = document.querySelector("#source-page");
const closeButton = document.querySelector("#source-close");
const references = [...document.querySelectorAll("[data-line]")];
const lines = [...document.querySelectorAll("#source-lines li")];
const branches = [...document.querySelectorAll(".branch-toggle")];
const overlay = matchMedia("(max-width: 1100px)");
let selected = null;
let returnFocus = null;

function controlledElement(button) {
  return document.getElementById(button.getAttribute("aria-controls"));
}

function setExpanded(button, expanded) {
  controlledElement(button).hidden = !expanded;
  button.setAttribute("aria-expanded", String(expanded));
}

function renderSource() {
  const previous = selected;
  const line = new URLSearchParams(location.hash.slice(1)).get("source");
  selected = references.find(reference => reference.dataset.line === line) ?? null;
  for (const reference of references) {
    if (reference === selected) reference.setAttribute("aria-current", "true");
    else reference.removeAttribute("aria-current");
  }
  panel.hidden = !selected;
  app.classList.toggle("app--with-source", Boolean(selected));
  for (const region of [app.querySelector(".main"), app.querySelector(".rail")]) {
    region.inert = Boolean(selected && overlay.matches);
  }
  if (selected) {
    for (const branch of branches) {
      if (controlledElement(branch).contains(selected)) setExpanded(branch, true);
    }
    document.querySelector("#source-cite").textContent = `引用箇所 · ${line} 行`;
    document.querySelector("#full-record").href = selected.getAttribute("href");
    for (const entry of lines) {
      entry.hidden = Math.abs(entry.value - Number(line)) > 1;
      if (entry.value === Number(line)) entry.setAttribute("aria-current", "true");
      else entry.removeAttribute("aria-current");
    }
    if (previous !== selected) closeButton.focus({ preventScroll: true });
  } else {
    (returnFocus ?? previous)?.focus({ preventScroll: true });
    returnFocus = null;
  }
}

function closeSource(focusTarget = selected) {
  returnFocus = focusTarget;
  const depth = history.state?.wbsSourceDepth;
  if (depth) {
    history.go(-depth);
  } else {
    const hash = new URLSearchParams(location.hash.slice(1));
    hash.delete("source");
    history.replaceState(null, "", hash.size ? `#${hash}` : location.pathname);
    renderSource();
  }
}

for (const branch of branches) {
  branch.addEventListener("click", () => {
    const expanded = branch.getAttribute("aria-expanded") === "true";
    setExpanded(branch, !expanded);
    if (expanded && controlledElement(branch).contains(selected)) closeSource(branch);
  });
}
for (const button of document.querySelectorAll(".detail-toggle")) {
  button.addEventListener("click", () => {
    setExpanded(button, button.getAttribute("aria-expanded") === "false");
  });
}

function revealWork(hash, focusDetail = false) {
  const row = document.getElementById(hash.slice(1));
  if (!row?.matches(".work-row")) return;
  for (const branch of branches) {
    if (controlledElement(branch).contains(row)) setExpanded(branch, true);
  }
  const button = row.querySelector(".detail-toggle");
  setExpanded(button, true);
  if (focusDetail) button.focus({ preventScroll: true });
  row.scrollIntoView({ block: "start" });
}

for (const link of document.querySelectorAll(".dependency-link")) {
  link.addEventListener("click", event => {
    if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    revealWork(link.hash, true);
  });
}
window.addEventListener("hashchange", () => revealWork(location.hash));
for (const reference of references) {
  reference.addEventListener("click", event => {
    if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    const hash = new URLSearchParams(location.hash.slice(1));
    hash.set("source", reference.dataset.line);
    const depth = history.state?.wbsSourceDepth ?? (selected ? null : 0);
    history.pushState({ wbsSourceDepth: depth === null ? null : depth + 1 }, "", `#${hash}`);
    renderSource();
  });
}
closeButton.addEventListener("click", () => closeSource());
document.addEventListener("keydown", event => {
  if (event.key === "Escape" && selected) closeSource();
});
overlay.addEventListener("change", renderSource);
window.addEventListener("popstate", renderSource);

const theme = new URLSearchParams(location.hash.slice(1)).get("theme");
if (theme === "dark" || theme === "light") document.documentElement.dataset.theme = theme;
renderSource();
revealWork(location.hash);

// @designer [bridge-codex2] (operator-supervised)
