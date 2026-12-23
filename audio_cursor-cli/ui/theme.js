// Before the first paint. The program puts the setting in the address.
(() => {
  const dark = matchMedia('(prefers-color-scheme: dark)');
  let choice = new URLSearchParams(location.search).get('theme') || 'system';
  const show = () => { document.documentElement.dataset.theme = choice === 'system' ? (dark.matches ? 'dark' : 'light') : choice; };
  dark.addEventListener('change', show);
  window.setTheme = (theme) => { choice = theme; show(); };
  show();
})();
