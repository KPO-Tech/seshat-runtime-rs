import type { TFunction } from 'i18next'
import { describe, expect, it } from 'vitest'
import { errorMarkdown, errorPresentation } from './streamErrors'

// The texts of a failed turn: the kind the host named, or the one read from an older host's words (streamErrors.ts).

// The catalogue is not loaded here: a key answers as itself, which is what is asserted on.
const t = ((key: string) => key) as unknown as TFunction

describe('errorPresentation', () => {
  it('uses the kind the host named', () => {
    expect(errorPresentation('whatever it says', 'auth', t)).toEqual({
      title: 'chat:chat.streaming.streamErrors.authTitle',
      hint: 'chat:chat.streaming.streamErrors.authHint',
    })
  })

  it('reads the kind of an older host from its words', () => {
    expect(errorPresentation('Rate limit exceeded, retry in 20s', undefined, t).title).toBe(
      'chat:chat.streaming.streamErrors.rate_limitTitle',
    )
    expect(errorPresentation('raw_status_code":403 tier_not_allowed', undefined, t).title).toBe(
      'chat:chat.streaming.streamErrors.accessTitle',
    )
    expect(errorPresentation('Failed to send request: timeout', undefined, t).title).toBe(
      'chat:chat.streaming.streamErrors.networkTitle',
    )
  })

  it('falls back to the provider, never to an unknown kind, when a kind it does not know is named', () => {
    expect(errorPresentation('boom', 'a_kind_from_a_later_host', t).title).toBe(
      'chat:chat.streaming.streamErrors.providerTitle',
    )
    expect(errorPresentation('boom', undefined, t).title).toBe('chat:chat.streaming.streamErrors.providerTitle')
  })
})

describe('errorMarkdown', () => {
  it('shows the title, what to do, then the provider’s own words in a code block', () => {
    const markdown = errorMarkdown('Provider said 500', 'provider', t)
    expect(markdown).toBe(
      '> chat:chat.streaming.streamErrors.providerTitle\n\n' +
        'chat:chat.streaming.streamErrors.providerHint\n\n' +
        '```\nProvider said 500\n```',
    )
  })
})
