import type { TFunction } from 'i18next'
import { describe, expect, it } from 'vitest'
import en from '../i18n/locales/en/chat.json'
import fr from '../i18n/locales/fr/chat.json'
import { analyticsStepLabel, rowsPhrase } from './stepLabel'

/** The catalogue of a language as i18next reads it: "chat:chat.analytics.key", plural by _one / _other, {{name}} filled in. */
function translator(catalogue: { chat: { analytics: Record<string, string> } }): TFunction {
  return ((key: string, values: Record<string, unknown> = {}) => {
    const name = key.replace('chat:chat.analytics.', '')
    const table = catalogue.chat.analytics
    const text = typeof values.count === 'number' ? table[`${name}_${values.count === 1 ? 'one' : 'other'}`] ?? table[name] : table[name]
    if (text === undefined) throw new Error(`no text for ${key}`)
    return text.replace(/\{\{(\w+)\}\}/g, (_, k: string) => String(values[k]))
  }) as unknown as TFunction
}
const tr = translator(fr)
const step = (name: string, input: Record<string, unknown> = {}, t = tr) => analyticsStepLabel({ name: `mcp__analytics__${name}`, input }, t)

describe('analyticsStepLabel', () => {
  it('names the folder and the files, not the paths', () => {
    expect(step('open_project', { folder: 'C:\\data\\projet-sante' })).toBe('Ouverture du projet projet-sante')
    expect(step('import_files', { files: [{ path: 'C:\\d\\patients.csv' }, { path: '/d/consultations.csv' }] })).toBe('Import de patients.csv, consultations.csv')
    expect(step('import_files', { files: ['a', 'b', 'c', 'd'].map((n) => ({ path: `${n}.csv` })) })).toBe('Import de a.csv, b.csv et 2 autres')
    expect(step('import_files', { files: ['a', 'b', 'c'].map((n) => ({ path: `${n}.csv` })) })).toBe('Import de a.csv, b.csv et 1 autre')
  })
  it('gives the title of a query, else a plain line', () => {
    expect(step('query', { title: 'Consultations par département', sql: 'SELECT 1' })).toBe('Requête : Consultations par département')
    expect(step('query', { sql: 'SELECT 1' })).toBe('Requête sur les données')
    expect(step('profile', { table: 'patients' })).toBe('Profil de la table patients')
  })
  it('says what the analyst tools do', () => {
    expect(step('describe')).toBe('Lecture de la structure des tables')
    expect(step('describe', { table: 'visites' })).toBe('Profil de la table visites')
    expect(step('sample', { source: 'visites' })).toBe('Quelques lignes de visites')
    expect(step('chart', { title: 'Par district' })).toBe('Graphique : Par district')
    expect(step('remember', { note: 'x' })).toBe('Note gardée sur les données')
    expect(step('chart', {}, translator(en))).toBe('Chart over a result')
  })
  it('names a report by its title', () => {
    expect(step('create_report', { title: 'Consultations 2025' })).toBe('Création du rapport Consultations 2025')
    expect(step('create_report')).toBe("Création d'un rapport")
  })
  it('speaks English too', () => {
    const t = translator(en)
    expect(step('query', { title: 'Visits' }, t)).toBe('Query: Visits')
    expect(step('import_files', { files: ['a', 'b', 'c', 'd'].map((n) => ({ path: `${n}.csv` })) }, t)).toBe('Importing a.csv, b.csv and 2 others')
    expect(rowsPhrase(1, t)).toBe('1 row')
  })
  it('leaves other tools alone and survives odd input', () => {
    expect(analyticsStepLabel({ name: 'read_file', input: {} }, tr)).toBeNull()
    expect(step('import_files', { files: 'x' })).toBe('Import de fichiers')
    expect(step('unknown')).toBeNull()
  })
  it('agrees a single row', () => {
    expect([rowsPhrase(1, tr), rowsPhrase(12, tr)]).toEqual(['1 ligne', '12 lignes'])
  })
})
