// Runs in the document head, before the first styled frame.
window.prawkoTheme = (() => {
  const key = "prawko-theme";
  const system = matchMedia("(prefers-color-scheme: dark)");
  let preference = "system";

  function readPreference() {
    try {
      const value = localStorage.getItem(key);
      preference = value === "dark" || value === "light" ? value : "system";
    } catch {
      // Keep the in-memory choice when storage is unavailable.
    }
  }

  function apply() {
    const dark = preference === "dark" || (preference === "system" && system.matches);
    const theme = dark ? "dark" : "light";
    document.documentElement.dataset.theme = theme;
    document.querySelector('meta[name="color-scheme"]').content = theme;
    document.querySelector('meta[name="theme-color"]').content = dark ? "#111c2a" : "#f5f4ef";
    window.dispatchEvent(new Event("prawko-theme-change"));
  }

  readPreference();
  apply();
  system.addEventListener("change", () => {
    if (preference === "system") apply();
  });
  window.addEventListener("storage", (event) => {
    if (event.key === key || event.key === null) {
      readPreference();
      apply();
    }
  });

  return {
    get preference() { return preference; },
    set(value) {
      preference = value;
      try {
        localStorage.setItem(key, value);
      } catch {
        // This tab can still use the chosen theme.
      }
      apply();
    },
  };
})();
