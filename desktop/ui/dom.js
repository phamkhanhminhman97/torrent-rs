export const $ = (selector, root = document) => root.querySelector(selector);

/// h("button", { type: "button", class: "primary", onclick }, "Label")
export function h(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (value == null || value === false) continue;
    if (key.startsWith("on")) node[key] = value;
    else if (key in node && key !== "list" && typeof value !== "string") node[key] = value;
    else node.setAttribute(key, value === true ? "" : value);
  }
  node.append(...children.flat().filter((child) => child != null && child !== false));
  return node;
}

const SVG = "http://www.w3.org/2000/svg";

/// One of the drawings at the top of index.html. The words beside it carry the meaning.
export function icon(name) {
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("aria-hidden", "true");
  svg.append(document.createElementNS(SVG, "use"));
  return setIcon(svg, name);
}

export function setIcon(svg, name) {
  const use = svg.firstElementChild, link = "#i-" + name;
  if (use.getAttribute("href") !== link) use.setAttribute("href", link);
  return svg;
}

/// A <select> with our own arrow. The menu itself is the one macOS draws.
export const select = (props, options, value) =>
  h("span", { class: "select" }, h("select", props, Object.entries(options).map(([key, label]) => h("option", { value: key, selected: key === value }, label))));

/// Writes text only when it changed, so selections and screen readers are left alone.
export function text(node, value) {
  if (node.textContent !== value) node.textContent = value;
}

/// Opens a dialog that Escape and a click outside both close.
export function openDialog(dialog) {
  // Braces matter: returning false here would cancel every click inside.
  dialog.onclick = (event) => {
    if (event.target === dialog) dialog.close();
  };
  if (!dialog.open) dialog.showModal();
}
