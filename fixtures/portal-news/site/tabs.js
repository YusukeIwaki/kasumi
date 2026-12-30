// Turns the category links into tabs that switch panels without a navigation.
const tabs = Array.from(document.querySelectorAll('[role="tab"]'));
for (const tab of tabs) {
  tab.addEventListener("click", (event) => {
    event.preventDefault();
    for (const other of tabs) {
      const selected = other === tab;
      other.setAttribute("aria-selected", String(selected));
      document.getElementById(other.getAttribute("aria-controls")).hidden = !selected;
    }
  });
}
