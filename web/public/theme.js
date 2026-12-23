// Runs before the first paint, so a chosen theme never flashes.
try {
  var theme = localStorage.getItem('theme')
  if (theme === 'light' || theme === 'dark') document.documentElement.dataset.theme = theme
} catch (error) {
  // Storage can be blocked. The system theme applies then.
}
