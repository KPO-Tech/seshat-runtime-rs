import { describe, expect, it } from 'vitest'
import { environmentRows } from './sessionOverview'

const folderRow = (folder?: string) => environmentRows({ folder }).find((row) => row.label === 'Folder')

describe('environmentRows', () => {
  it('names the folder the agent works in and keeps its path for the hover', () => {
    expect(folderRow('D:\\code\\seshat-runtime-rs')).toEqual({
      label: 'Folder',
      value: 'seshat-runtime-rs',
      title: 'D:\\code\\seshat-runtime-rs'
    })
    expect(folderRow('/home/me/work/app/')?.value).toBe('app')
  })

  it('draws no folder row without a folder', () => {
    expect(folderRow()).toBeUndefined()
  })
})
