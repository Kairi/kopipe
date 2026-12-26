// Shared by index.html and ja.html. Each page holds its own words in #home-text.
const text = JSON.parse(document.getElementById("home-text").textContent);
const langLink = document.querySelector(".lang");

// Without JavaScript, every platform's steps stay visible.
const list = document.querySelector(".os");
const panels = [...document.querySelectorAll(".platform")];
const tabs = panels.map((panel) => {
  const tab = document.createElement("button");
  tab.type = "button";
  tab.id = `tab-${panel.id}`;
  tab.textContent = panel.dataset.name;
  tab.setAttribute("role", "tab");
  tab.setAttribute("aria-controls", panel.id);
  panel.setAttribute("role", "tabpanel");
  panel.tabIndex = 0;
  panel.setAttribute("aria-labelledby", tab.id);
  tab.addEventListener("click", () => {
    show(panel.id);
    // Switching language keeps the chosen system.
    langLink.hash = panel.id;
  });
  list.append(tab);
  return tab;
});
function show(id) {
  panels.forEach((panel, i) => {
    const on = panel.id === id;
    panel.hidden = !on;
    tabs[i].setAttribute("aria-selected", on);
    tabs[i].tabIndex = on ? 0 : -1;
  });
}
list.addEventListener("keydown", (event) => {
  const current = tabs.indexOf(document.activeElement);
  const next = {
    ArrowRight: (current + 1) % tabs.length,
    ArrowLeft: (current + tabs.length - 1) % tabs.length,
    Home: 0,
    End: tabs.length - 1,
  }[event.key];
  if (!Number.isInteger(next)) return;
  tabs[next].click();
  tabs[next].focus();
  event.preventDefault();
});
list.hidden = false;
const agent = navigator.userAgent;
show(/Windows/.test(agent) ? "windows" : /Mac OS|iPhone|iPad/.test(agent) ? "macos" : "linux");
function followPlatformLink() {
  const asked = panels.find((panel) => `#${panel.id}` === location.hash);
  if (!asked) return;
  const wasHidden = asked.hidden;
  show(asked.id);
  langLink.hash = asked.id;
  if (wasHidden) asked.scrollIntoView({ behavior: "instant" });
}
followPlatformLink();
window.addEventListener("hashchange", followPlatformLink);

// Preview the checked samples locally. The request stays outside the output.
function setupHandoff(root, words) {
  if (!root || !words) return;
  const clips = [...root.querySelectorAll('.clips input[type="checkbox"]')];
  const button = root.querySelector(".insert");
  const label = button?.querySelector(".insert-label");
  const output = root.querySelector(".agent-output");
  const status = root.querySelector(".agent-status");
  if (!clips.length || !label || !output || !status) return;
  const keys = ["insert", "insertOne", "reset", "pick", "ready", "done"];
  if (!keys.every((key) => typeof words[key] === "string")) return;

  function render(pasted = false) {
    const selected = clips.filter((clip) => clip.checked);
    const n = selected.length;
    const action = n === 1 ? words.insertOne : words.insert;
    const message = n === 0 ? words.pick : pasted ? words.done : words.ready;
    button.disabled = n === 0;
    label.textContent = pasted ? words.reset : action.replace("{n}", n);
    status.textContent = message.replace("{n}", n);
    output.textContent = pasted ? selected.map((clip) => clip.value).join("\n") : "";
    output.hidden = !pasted;
    root.dataset.pasted = String(pasted);
  }

  button.addEventListener("click", () => {
    button.classList.remove("hinted");
    if (!output.hidden) {
      for (const clip of clips) clip.checked = clip.defaultChecked;
      render();
    } else {
      render(true);
      const next = root.querySelector(".after-demo");
      if (next && next.getBoundingClientRect().bottom > innerHeight) {
        next.scrollIntoView({ block: "nearest" });
      }
    }
  });
  for (const clip of clips) {
    clip.disabled = false;
    clip.addEventListener("change", () => render());
    clip.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" || event.isComposing || event.keyCode === 229) return;
      event.preventDefault();
      if (!event.repeat) button.click();
    });
  }
  render();
  button.hidden = false;

  document.querySelector(".try-handoff")?.addEventListener("click", (event) => {
    if (event.ctrlKey || event.shiftKey || event.metaKey || event.altKey) return;
    event.preventDefault();
    const action = button.disabled ? clips[0] : button;
    button.classList.add("hinted");
    action.focus({ preventScroll: true });
    const bounds = root.getBoundingClientRect();
    if (bounds.top < 0 || bounds.bottom > window.innerHeight) {
      root.scrollIntoView({ block: "center" });
    }
  });
}
setupHandoff(document.getElementById("handoff"), text.handoff);

// Demo. Everything is in this page: it never touches the clipboard or the network.
const demo = document.querySelector(".demo");
const [copyTime, copyLink] = demo.querySelectorAll(".source .btn");
const [openButton, pop, search, results, pasted, say, again] = [
  ".open", ".pop", ".pop input", "#demo-list", ".pasted", ".say", ".again",
].map((selector) => demo.querySelector(selector));
const finish = demo.querySelector(".finish");
const { samples } = text;
const sent = new Set();
let copied, shown, picked;

function draw(composing) {
  // NFKC also accepts full-width letters typed through a Japanese keyboard.
  const words = search.value.normalize("NFKC").toLowerCase().split(/\s+/).filter(Boolean);
  shown = copied.filter((item) =>
    words.every((word) => `${item.text} ${item.app} ${item.find ?? ""}`.toLowerCase().includes(word)),
  );
  picked = Math.max(0, Math.min(picked, shown.length - 1));
  results.replaceChildren(
    ...shown.map((item, i) => {
      const row = document.createElement("div");
      const app = document.createElement("small");
      row.id = `demo-item-${i}`;
      row.setAttribute("role", "option");
      row.setAttribute("aria-selected", i === picked);
      app.textContent = item.app + (item === samples.link ? text.last : text.first);
      row.append(item.text, app);
      // Keeps the focus in the search field, so no phone keyboard flashes.
      row.addEventListener("mousedown", (event) => event.preventDefault());
      row.addEventListener("click", () => paste(item));
      return row;
    }),
  );
  if (shown.length) search.setAttribute("aria-activedescendant", `demo-item-${picked}`);
  else {
    search.removeAttribute("aria-activedescendant");
    if (!composing) say.textContent = text.none;
  }
}
function copy(button, item, message, next) {
  copied.unshift(item);
  button.disabled = true;
  button.dataset.copied = "true";
  button.textContent = text.copied;
  say.textContent = message;
  next.disabled = false;
  next.focus();
}
function closePop() {
  pop.hidden = true;
  openButton.hidden = false;
  openButton.focus();
}
function paste(item) {
  if (sent.has(item)) {
    search.value = "";
    picked = 0;
    draw();
    say.textContent = text.already;
    return;
  }
  sent.add(item);
  // Like the popup, reopen on the clip just used. Copy order stays in the labels.
  copied = [item, ...copied.filter((clip) => clip !== item)];
  const line = document.createElement("div");
  line.textContent = item.text;
  pasted.append(line);
  const done = sent.size === copied.length;
  openButton.textContent = text.openAgain;
  say.textContent = done
    ? text.done
    : item === samples.time
      ? text.pastedTime
      : text.pastedLink;
  if (done) {
    pop.hidden = true;
    again.hidden = finish.hidden = false;
    again.focus();
  } else closePop();
}
function reset() {
  copied = [];
  sent.clear();
  picked = 0;
  pasted.replaceChildren();
  say.textContent = "";
  copyTime.textContent = text.copyTime;
  copyLink.textContent = text.copyLink;
  delete copyTime.dataset.copied;
  delete copyLink.dataset.copied;
  copyTime.disabled = false;
  openButton.textContent = text.open;
  copyLink.disabled = openButton.disabled = true;
  openButton.hidden = false;
  pop.hidden = again.hidden = finish.hidden = true;
}
copyTime.addEventListener("click", () =>
  copy(copyTime, samples.time, text.copiedTime, copyLink),
);
copyLink.addEventListener("click", () =>
  copy(
    copyLink,
    samples.link,
    text.copiedLink,
    openButton,
  ),
);
openButton.addEventListener("click", () => {
  search.value = "";
  picked = 0;
  say.textContent = "";
  pop.hidden = false;
  openButton.hidden = true;
  draw();
  // On touch screens, focusing the field would cover the list with a keyboard.
  (matchMedia("(pointer: coarse)").matches ? pop : search).focus();
});
search.addEventListener("input", (event) => {
  picked = 0;
  say.textContent = "";
  draw(event.isComposing);
});
search.addEventListener("compositionend", () => draw());
pop.addEventListener("keydown", (event) => {
  // Safari reports the Enter that ends a conversion as key code 229.
  if (event.isComposing || event.keyCode === 229) return;
  const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
  if (step) {
    if (shown.length) picked = (picked + step + shown.length) % shown.length;
    draw();
  } else if (event.key === "Enter") {
    if (shown[picked]) paste(shown[picked]);
  } else if (event.key === "Escape") closePop();
  else return;
  event.preventDefault();
});
again.addEventListener("click", () => {
  reset();
  copyTime.focus();
});
reset();
demo.hidden = false;

// Selects the command for the visitor to copy. This page never writes to the clipboard.
document.querySelectorAll(".copy-btn").forEach((button) => {
  const label = button.textContent;
  button.hidden = false;
  button.addEventListener("click", () => {
    getSelection().selectAllChildren(button.previousElementSibling);
    button.textContent = text.selected;
    setTimeout(() => (button.textContent = label), 2500);
  });
});
