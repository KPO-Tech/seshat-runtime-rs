/**
 * What the Playwright browser's settings say. In Studio's window the agent drives the browser panel's own tabs: there is
 * no window of its own to show, no profile of its own to sign in to, and the browser installed is not the one driven.
 */
export function playwrightWords(inApp: boolean, browserFound: boolean) {
  if (inApp) return { intro: 'playwright.introApp', browserHint: 'playwright.browserInApp', ownWindow: false }
  return { intro: 'playwright.intro', browserHint: browserFound ? 'playwright.browserFound' : 'playwright.browserMissing', ownWindow: true }
}
