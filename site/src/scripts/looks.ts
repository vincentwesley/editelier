// Looks comparer: the range moves the line between "no look" and the picked look; the buttons swap the look.
const fig = document.querySelector<HTMLElement>(".compare");
const range = document.querySelector<HTMLInputElement>("[data-split]");
const after = document.querySelector<HTMLImageElement>("[data-after]");
const tag = document.querySelector<HTMLElement>("[data-after-name]");
const out = document.querySelector<HTMLElement>("[data-line-out]");

if (fig && range && after && tag && out) {
  const split = () => fig.style.setProperty("--split", `${range.value}%`);
  range.addEventListener("input", split);
  split();
  for (const b of document.querySelectorAll<HTMLButtonElement>(".look")) {
    b.addEventListener("click", () => {
      const { look, name = "", line = "" } = b.dataset;
      for (const o of document.querySelectorAll(".look")) o.setAttribute("aria-pressed", String(o === b));
      after.src = `/shots/look-${look}.webp`;
      after.alt = `Canyon landscape with the ${name} look`;
      tag.textContent = name;
      out.textContent = `${name}: ${line}`;
    });
  }
}
