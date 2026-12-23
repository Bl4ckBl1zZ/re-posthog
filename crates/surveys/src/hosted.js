// Shows one survey with posthog-js, which also sends the answers. The page is sandboxed: it has
// no cookies and no storage, and can read nothing of the app on the same address.
(() => {
  const { survey, token } = JSON.parse(document.getElementById('data').textContent)
  const place = document.getElementById('survey')
  const look = survey.appearance ?? {}

  /** Black or white, whichever can be read on the colour. */
  const on = (colour) => {
    const hex = /^#([\da-f]{2})([\da-f]{2})([\da-f]{2})$/i.exec(colour ?? '')
    if (!hex) return undefined
    const [red, green, blue] = hex.slice(1).map((part) => parseInt(part, 16))
    return red * 0.299 + green * 0.587 + blue * 0.114 > 140 ? '#111111' : '#ffffff'
  }
  const styles = {
    '--background': look.backgroundColor,
    '--text': look.textColor ?? on(look.backgroundColor),
    '--border': look.borderColor,
    '--radius': look.borderRadius,
    '--button': look.submitButtonColor,
    '--button-text': look.submitButtonTextColor ?? on(look.submitButtonColor),
    '--rating': look.ratingButtonColor,
    '--rating-text': on(look.ratingButtonColor),
    '--active': look.ratingButtonActiveColor,
    '--active-text': on(look.ratingButtonActiveColor),
    '--input': look.inputBackground,
    '--input-text': look.inputTextColor ?? on(look.inputBackground),
  }
  for (const [name, value] of Object.entries(styles)) {
    if (value) document.documentElement.style.setProperty(name, value)
  }

  // What a link has behind `?` says where the answers come from. PostHog has the same names.
  const search = new URLSearchParams(location.search)
  const own = ['distinct_id', 'display_language', 'embed', 'auto_submit', '__posthog_debug__']
  const properties = {}
  for (const [name, value] of search) {
    if (own.includes(name.toLowerCase()) || /^q\d+$/i.test(name) || name.startsWith('$')) continue
    properties[name] = /^-?\d{1,15}(\.\d+)?$/.test(value) ? Number(value) : value === 'true' || (value === 'false' ? false : value)
  }
  const person = search.get('distinct_id')
  const language = search.get('display_language')

  let isShown = false
  posthog.init(token, {
    api_host: location.origin,
    persistence: 'memory',
    advanced_enable_surveys: true,
    advanced_disable_flags: true,
    disable_surveys_automatic_display: true,
    disable_session_recording: true,
    disable_web_experiments: true,
    capture_pageview: false,
    capture_pageleave: false,
    autocapture: false,
    rageclick: false,
    capture_performance: false,
    capture_heatmaps: false,
    capture_dead_clicks: false,
    capture_exceptions: false,
    surveys: { prefillFromUrl: true },
    ...(person && { bootstrap: { distinctID: person, isIdentifiedID: true } }),
    ...(language && { override_display_language: language }),
    loaded: (posthog) => {
      posthog.onSurveysLoaded(() => {
        const manager = posthog.surveys._surveyManager
        if (isShown || !manager) return
        isShown = true
        place.textContent = ''
        manager.renderSurvey({ ...survey, appearance: { whiteLabel: true, ...look } }, place, properties)
      })
    },
  })

  // A page around this one can make its frame as high as the survey.
  if (search.get('embed') === 'true' && window.parent !== window) {
    new ResizeObserver(() => {
      const height = Math.ceil(place.getBoundingClientRect().height)
      window.parent.postMessage({ type: 'posthog:survey:height', surveyId: survey.id, height }, '*')
    }).observe(place)
  }
})()
