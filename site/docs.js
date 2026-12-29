// Shared by the manuals, functions.html and examples.html. Without it, everything stays readable.
const words = document.body.dataset;

for (const box of document.querySelectorAll(".docs-main .code-box")) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "copy-btn";
  button.textContent = words.copy;
  button.addEventListener("click", async () => {
    await navigator.clipboard.writeText(box.querySelector("pre").textContent);
    button.textContent = words.copied;
    setTimeout(() => (button.textContent = words.copy), 1500);
  });
  box.append(button);
}

for (const filter of document.querySelectorAll(".filter")) {
  const input = filter.querySelector("input");
  const status = filter.querySelector("p");
  const groups = [...filter.parentElement.querySelectorAll(".key-group")];
  const update = () => {
    const terms = input.value.toLowerCase().split(/\s+/).filter(Boolean);
    let shown = 0;
    for (const group of groups) {
      const title = group.querySelector("h4").textContent.toLowerCase();
      let here = 0;
      for (const row of group.querySelectorAll("tbody tr")) {
        const text = title + " " + row.textContent.toLowerCase();
        row.hidden = !terms.every((term) => text.includes(term));
        here += !row.hidden;
      }
      group.hidden = !here;
      shown += here;
    }
    status.textContent = shown ? "" : status.dataset.none;
  };
  input.addEventListener("input", update);
  input.addEventListener("keydown", (event) => {
    if (event.key !== "Escape") return;
    input.value = "";
    update();
  });
  filter.hidden = false;
}

// A link can point into a closed fold or a filtered row.
function reveal() {
  const target = document.getElementById(decodeURIComponent(location.hash.slice(1)));
  if (!target) return;
  const fold = target.closest("details.fold");
  if (fold) fold.open = true;
  if (target.closest("[hidden]")) {
    for (const input of document.querySelectorAll(".filter input")) {
      input.value = "";
      input.dispatchEvent(new Event("input"));
    }
  }
  target.scrollIntoView();
}
window.addEventListener("hashchange", reveal);
if (location.hash) reveal();

const toc = document.querySelector(".toc");
const narrow = matchMedia("(max-width: 1000px)");
const fit = () => (toc.open = !narrow.matches);
narrow.addEventListener("change", fit);
fit();
toc.addEventListener("click", (event) => {
  if (narrow.matches && event.target.closest("a")) toc.open = false;
});
toc.classList.add("live");
const links = [...toc.querySelectorAll("a")];
const targets = links.map((link) => document.getElementById(link.hash.slice(1)));
let current;
function follow() {
  let index = 0;
  targets.forEach((target, i) => {
    if (target.getBoundingClientRect().top < 120) index = i;
  });
  if (innerHeight + scrollY >= document.documentElement.scrollHeight - 2) index = links.length - 1;
  const link = links[index];
  if (link === current) return;
  current?.removeAttribute("aria-current");
  link.setAttribute("aria-current", "true");
  current = link;
  for (const open of toc.querySelectorAll("li.open")) open.classList.remove("open");
  link.closest("nav > ul > li").classList.add("open");
  if (narrow.matches) return;
  const box = toc.getBoundingClientRect();
  const at = link.getBoundingClientRect();
  if (at.top < box.top || at.bottom > box.bottom) toc.scrollTop += at.top - box.top - box.height / 3;
}
let queued = false;
addEventListener("scroll", () => {
  if (queued) return;
  queued = true;
  requestAnimationFrame(() => {
    queued = false;
    follow();
  });
}, { passive: true });
follow();
