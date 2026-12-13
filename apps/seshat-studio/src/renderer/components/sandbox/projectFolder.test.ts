import { describe, expect, it } from 'vitest'
import { folderNotice, type ProjectFolder } from './projectFolder'

const folder = (state: ProjectFolder['state'], repaired = false, reason = '', preparing = false): ProjectFolder => ({ state, repaired, reason, preparing })

describe('folderNotice', () => {
  it('says nothing when commands run in the folder, or no sandbox runs them', () => {
    expect(folderNotice(null, true)).toBeNull()
    expect(folderNotice(folder('off', true), true)).toBeNull()
    expect(folderNotice(folder('ready'), true)).toBeNull()
  })

  it('offers a repair, or says why none can help', () => {
    expect(folderNotice(folder('needs_repair'), false)).toEqual({ kind: 'repair' })
    expect(folderNotice(folder('refused', false, 'it is a drive'), false)).toEqual({ kind: 'refused', reason: 'it is a drive' })
  })

  it('says a folder is being prepared, before saying it was repaired', () => {
    expect(folderNotice(folder('ready', false, '', true), false)).toEqual({ kind: 'preparing' })
    expect(folderNotice(folder('ready', true, '', true), true)).toEqual({ kind: 'preparing' })
    expect(folderNotice(folder('needs_repair', false, '', true), false)).toEqual({ kind: 'repair' })
  })

  it('says a folder was repaired only where its undo belongs', () => {
    expect(folderNotice(folder('ready', true), true)).toEqual({ kind: 'repaired' })
    expect(folderNotice(folder('ready', true), false)).toBeNull()
  })
})
