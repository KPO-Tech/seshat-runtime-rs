import { describe, expect, it } from 'vitest'
import type { TFunction } from 'i18next'
import { environmentRows } from './sessionOverview'

// The key stands for the text: what is checked is which row says what.
const t = ((key: string) => key) as unknown as TFunction

const folderRow = (folder?: string) => environmentRows({ folder }, t).find((row) => row.label === 'chat.panels.sessionOverview.folder')

describe('environmentRows', () => {
  it('names the folder the agent works in and keeps its path for the hover', () => {
    expect(folderRow('D:\\code\\seshat-runtime-rs')).toEqual({
      label: 'chat.panels.sessionOverview.folder',
      value: 'seshat-runtime-rs',
      title: 'D:\\code\\seshat-runtime-rs'
    })
    expect(folderRow('/home/me/work/app/')?.value).toBe('app')
  })

  it('draws no folder row without a folder', () => {
    expect(folderRow()).toBeUndefined()
  })
})
