import { describe, expect, it } from 'vitest'
import type { ProviderSetting } from '@renderer/api/types'
import { embeddingChoice, embeddingProviders, embeddingSuggestions, isLocalAddress, sendsMemoriesAway } from './embeddingSettings'

const provider = (over: Partial<ProviderSetting>): ProviderSetting => ({
  id: 'p',
  user_id: 'local',
  provider: 'openai',
  name: 'P',
  auth_kind: 'api_key',
  base_url: 'https://api.openai.com/v1',
  model_id: '',
  has_api_key: true,
  is_default: false,
  connection_status: 'connected',
  created_at: 0,
  updated_at: 0,
  ...over
})

describe('isLocalAddress', () => {
  it('knows this machine', () => {
    expect(isLocalAddress('http://localhost:11434')).toBe(true)
    expect(isLocalAddress('http://127.0.0.1:8080/v1')).toBe(true)
    expect(isLocalAddress('https://api.openai.com/v1')).toBe(false)
    expect(isLocalAddress('not an address')).toBe(false)
  })
})

describe('embeddingProviders', () => {
  it('keeps a local Ollama and the providers that can answer, and drops a sign-in account', () => {
    const list = [
      provider({ id: 'ollama', provider: 'ollama', has_api_key: false, auth_kind: 'none', connection_status: '' }),
      provider({ id: 'openai' }),
      provider({ id: 'nokey', has_api_key: false, connection_status: 'unknown' }),
      provider({ id: 'chatgpt', auth_kind: 'oauth', has_api_key: false })
    ]
    expect(embeddingProviders(list).map((p) => p.id)).toEqual(['ollama', 'openai'])
  })
})

describe('what is proposed and what leaves the machine', () => {
  it('proposes local models for a local provider and hosted ones otherwise', () => {
    const ollama = provider({ provider: 'ollama', base_url: 'http://localhost:11434' })
    expect(embeddingSuggestions(ollama)).toContain('bge-m3')
    expect(embeddingSuggestions(provider({}))).toContain('text-embedding-3-small')
    expect(embeddingSuggestions(undefined)).toEqual([])
  })

  it('says when the memories are sent away', () => {
    expect(sendsMemoriesAway(provider({ provider: 'ollama', base_url: 'http://localhost:11434' }))).toBe(false)
    expect(sendsMemoriesAway(provider({ provider: 'openai', base_url: 'http://127.0.0.1:8080/v1' }))).toBe(false)
    expect(sendsMemoriesAway(provider({}))).toBe(true)
    expect(sendsMemoriesAway(undefined)).toBe(false)
  })
})

describe('embeddingChoice', () => {
  it('needs both parts', () => {
    expect(embeddingChoice(' ollama ', ' bge-m3 ')).toEqual({ provider: 'ollama', model: 'bge-m3' })
    expect(embeddingChoice('ollama', '  ')).toBeNull()
    expect(embeddingChoice('', 'bge-m3')).toBeNull()
  })
})
