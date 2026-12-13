import { describe, expect, it } from 'vitest'
import type { ProviderSetting } from '@renderer/api/types'
import type { SearchProviderConfig } from './webSearchTypes'
import { searchIsKeylessOnly, semanticRerankNotice } from './webSearchUtils'

const provider = (name: string): SearchProviderConfig => ({ provider: name, enabled: true, has_api_key: true, requires_api_key: false }) as SearchProviderConfig

describe('searchIsKeylessOnly', () => {
  it('is true when the keyless sources are all that is ready', () => {
    expect(searchIsKeylessOnly([provider('keyless')])).toBe(true)
  })

  it('is false as soon as a real search provider is ready, or when nothing is', () => {
    expect(searchIsKeylessOnly([provider('keyless'), provider('tavily')])).toBe(false)
    expect(searchIsKeylessOnly([provider('brave')])).toBe(false)
    expect(searchIsKeylessOnly([])).toBe(false)
  })
})

describe('semanticRerankNotice', () => {
  const ollama = { id: 'ollama', provider: 'ollama', name: 'Ollama', base_url: 'http://127.0.0.1:11434' } as ProviderSetting
  const hosted = { id: 'openai', provider: 'openai', name: 'OpenAI', base_url: 'https://api.openai.com/v1' } as ProviderSetting

  it('says nothing while the toggle is off', () => {
    expect(semanticRerankNotice(false, null, [ollama])).toBeNull()
    expect(semanticRerankNotice(false, { provider: 'openai', model: 'm' }, [hosted])).toBeNull()
  })

  it('says there is no model to do it when none is chosen', () => {
    expect(semanticRerankNotice(true, null, [ollama])).toEqual({ kind: 'none' })
    expect(semanticRerankNotice(true, undefined, [])).toEqual({ kind: 'none' })
  })

  it('warns only when the chosen provider is not on this machine', () => {
    expect(semanticRerankNotice(true, { provider: 'ollama', model: 'bge-m3' }, [ollama, hosted])).toBeNull()
    expect(semanticRerankNotice(true, { provider: 'openai', model: 'm' }, [ollama, hosted])).toEqual({ kind: 'remote', name: 'OpenAI' })
  })
})
