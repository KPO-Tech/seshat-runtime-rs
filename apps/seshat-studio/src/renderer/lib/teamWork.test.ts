import { describe, expect, it } from 'vitest'
import { askOf, firstHead, meetingOf, meetingPeople, questionFrom, type Meeting, memberStates, roleSession, teamConversation, wokenBy, type TeamAsk, type Wakeup } from './teamWork'

const wake = (role: string, more: Partial<Wakeup> = {}): Wakeup => ({ team: 'crew', role, running: false, attempts: 0, last_error: null, ...more })

describe('memberStates', () => {
  it('says who works, who waits and who tries again, for this team only', () => {
    const states = memberStates(
      [wake('ada', { running: true, last_error: 'old' }), wake('nia'), wake('rex', { attempts: 1, last_error: 'the model is down' }), wake('zed', { team: 'other' })],
      'crew',
    )
    expect([...states]).toEqual([
      ['ada', { state: 'working' }],
      ['nia', { state: 'queued' }],
      ['rex', { state: 'retrying', error: 'the model is down' }],
    ])
  })
})

describe('teamConversation', () => {
  const session = (session_id: string, source: string, project_id: string, created_at: number) => ({ session_id, source, project_id, created_at })

  it('finds the oldest conversation of the team in its project', () => {
    const sessions = [session('b', 'team:crew', 'app', 2), session('a', 'team:crew', 'app', 1), session('c', 'team:other', 'app', 0)]
    expect(teamConversation(sessions, 'crew', 'app')).toBe('a')
  })

  it('takes none left in another project', () => {
    expect(teamConversation([session('a', 'team:crew', 'old', 1)], 'crew', 'app')).toBeNull()
  })
})

describe('firstHead', () => {
  const role = (id: string, reports_to: string | null = null, enabled = true) => ({ id, reports_to, enabled })

  it('takes a member that is on and reports to no one', () => {
    expect(firstHead([role('dev', 'cto'), role('gone', null, false), role('cto')])).toBe('cto')
  })

  it('takes any member that is on when every head is off, and none when none is', () => {
    expect(firstHead([role('cto', null, false), role('dev', 'cto')])).toBe('dev')
    expect(firstHead([role('cto', null, false)])).toBeNull()
  })
})

describe('roleSession', () => {
  const cards = [
    { session_id: 's1', team: 'other', role: 'ada' },
    { session_id: 's2', team: 'crew', role: 'ada' },
  ]

  it('takes the session of this role of this team, and none for one never woken', () => {
    expect(roleSession(cards, 'crew', 'ada')).toBe('s2')
    expect(roleSession(cards, 'crew', 'nia')).toBeNull()
  })
})

describe('wokenBy', () => {
  const said = (role: string, text: string) => ({ role, content: [{ type: 'text', text }] })
  const wake = "You were woken because 2 message(s) wait for you in your team's mailbox. Each says who wrote it."

  it('knows the text the host wakes a role with, and nothing else', () => {
    expect(wokenBy(said('user', wake))).toBe(2)
    expect(wokenBy(said('assistant', wake))).toBeNull()
    expect(wokenBy(said('user', `Look: ${wake}`))).toBeNull()
    expect(wokenBy({ role: 'user', content: [] })).toBeNull()
  })
})

describe('askOf', () => {
  const asks: TeamAsk[] = [
    { id: 'ask-1', role: 'nia', tool: 'powershell', state: 'waiting' },
    { id: 'ask-2', role: 'rex', tool: 'bash', state: 'used' },
  ]
  const asking = (body: string) => ({ from: 'host', to: 'person' as const, body })

  it('finds the ask the host names to the person', () => {
    expect(askOf(asking('`nia` was refused `powershell`... (ask `ask-1`); approved, it runs once.'), asks)?.id).toBe('ask-1')
    expect(askOf(asking('... (ask `ask-2`) ...'), asks)?.state).toBe('used')
  })

  it('gives nothing for another message, so an agent cannot raise the buttons', () => {
    expect(askOf(asking('Nothing to approve here.'), asks)).toBeNull()
    expect(askOf({ from: 'nia', to: 'person', body: '(ask `ask-1`)' }, asks)).toBeNull()
    expect(askOf({ from: 'host', to: { roles: ['ada'] }, body: '(ask `ask-1`)' }, asks)).toBeNull()
  })
})

describe('questionFrom', () => {
  const body = '`nia` asks you, in a turn no one watched (answer by writing to `nia` in the journal; it is woken by it):'
  it('names the member whose questions the host passes on', () => {
    expect(questionFrom({ from: 'host', to: 'person', body }, ['ada', 'nia'])).toBe('nia')
  })
  it('gives nothing for an agent, another member or another message', () => {
    expect(questionFrom({ from: 'ada', to: 'person', body }, ['ada', 'nia'])).toBeNull()
    expect(questionFrom({ from: 'host', to: 'person', body }, ['ada'])).toBeNull()
    expect(questionFrom({ from: 'host', to: 'person', body: '`nia` was refused `bash`' }, ['nia'])).toBeNull()
  })
})

describe('meetingOf', () => {
  const meeting = { id: 'mt2', moderator: 'ada', participants: ['nia', 'ada', 'rex'] } as Meeting
  const report = 'Meeting `mt2` (Accent colour) was closed by `ada`.\n\n**Minutes:** Orange.'
  it('finds the meeting the host reports closed to the person', () => {
    expect(meetingOf({ from: 'host', to: 'person', body: report }, [meeting])?.id).toBe('mt2')
  })
  it('gives nothing for an agent, an unknown meeting or another message', () => {
    expect(meetingOf({ from: 'ada', to: 'person', body: report }, [meeting])).toBeNull()
    expect(meetingOf({ from: 'host', to: 'person', body: report.replace('mt2', 'mt9') }, [meeting])).toBeNull()
    expect(meetingOf({ from: 'host', to: 'person', body: 'Meeting soon.' }, [meeting])).toBeNull()
  })
  it('lists the moderator first and everyone once', () => {
    expect(meetingPeople(meeting)).toEqual(['ada', 'nia', 'rex'])
  })
})
