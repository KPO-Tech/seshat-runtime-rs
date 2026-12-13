import { describe, expect, it } from 'vitest'
import type { ProviderModel, ProviderSetting } from '@renderer/api/types'
import { contextSize, modelRows, providerInUse } from './roleModels'

const model = (id: string, name = id, context = 0) => ({ model_id: id, display_name: name, context_window: context }) as ProviderModel
const provider = (id: string, extra: Partial<ProviderSetting> = {}) => ({ id, provider: id, name: id, is_default: false, ...extra }) as ProviderSetting

describe('providerInUse', () => {
  it('is the default provider', () => {
    expect(providerInUse([provider('a', { has_api_key: true }), provider('b', { is_default: true })])?.id).toBe('b')
  })

  it('is the first that can answer when none is the default', () => {
    expect(providerInUse([provider('a'), provider('b', { has_api_key: true })])?.id).toBe('b')
  })
})

describe('modelRows', () => {
  const models = [model('deepseek-v4-flash', 'DeepSeek V4 Flash'), model('deepseek-v4-pro', 'DeepSeek V4 Pro')]

  it('keeps the models whose name or id holds every word', () => {
    expect(modelRows(models, null, 'v4 PRO').map((row) => row.id)).toEqual(['deepseek-v4-pro'])
  })

  it('puts first a role model the provider does not list, and says so', () => {
    const rows = modelRows(models, 'claude-opus', '')
    expect(rows[0]).toMatchObject({ id: 'claude-opus', unlisted: true })
    expect(rows).toHaveLength(3)
  })

  it('adds nothing for a listed model', () => {
    expect(modelRows(models, 'deepseek-v4-pro', '')).toHaveLength(2)
  })
})

describe('contextSize', () => {
  it('is short, and empty when not known', () => {
    expect([contextSize(128_000), contextSize(1_048_576), contextSize(0)]).toEqual(['128k', '1M', ''])
  })
})
