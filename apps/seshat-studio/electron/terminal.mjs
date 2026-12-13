// The terminal of the session panel (14.9f1): one pseudo-terminal per conversation, behind the page's xterm.
//
// A shell needs a terminal, not a pipe (its prompt, its colours, its line editing, a program that redraws the screen): node-pty gives one
// (ConPTY on Windows). What the shell writes goes to the page as `shell-data` events, its end as `shell-exit`. A session's shell is started
// again from scratch when the panel asks, and every shell ends with the window. (Ported from the Tauri shell's `terminal.rs`.)
import { existsSync, statSync } from 'node:fs'
import { delimiter, join } from 'node:path'
import pty from 'node-pty'

/** The shell to run: PowerShell 7 when it is on the PATH, else Windows PowerShell; elsewhere `$SHELL`, else bash if it is there, else sh. */
export function defaultShell(env = process.env, platform = process.platform) {
  if (platform === 'win32') {
    const onPath = (env.PATH ?? env.Path ?? '').split(delimiter).some((dir) => dir && existsSync(join(dir, 'pwsh.exe')))
    return { program: onPath ? 'pwsh.exe' : 'powershell.exe', args: ['-NoLogo'] }
  }
  const fallback = existsSync('/bin/bash') ? '/bin/bash' : '/bin/sh'
  return { program: env.SHELL || fallback, args: [] }
}

const isDirectory = (path) => {
  try {
    return statSync(path).isDirectory()
  } catch {
    return false
  }
}

/** The shells of the window, by the page's id (`shell:<session>`). `send(channel, payload)` tells the page. */
export function createTerminals({ send }) {
  const sessions = new Map()
  let next = 0

  return {
    /** Starts the shell of `id` in `cwd` (the one already running under that id ends first). */
    start({ id, cwd, cols, rows }) {
      if (!isDirectory(cwd)) throw new Error(`\`${cwd}\` is not a folder`)
      sessions.get(id)?.process.kill()
      sessions.delete(id)
      const { program, args } = defaultShell()
      const process_ = pty.spawn(program, args, {
        name: 'xterm-256color',
        cols: Math.max(1, cols | 0),
        rows: Math.max(1, rows | 0),
        cwd,
        env: { ...process.env, TERM: 'xterm-256color', COLORTERM: 'truecolor' }
      })
      // Which start of this id it is: a shell started again takes the id over, and the old one's end is not told.
      next += 1
      const generation = next
      sessions.set(id, { generation, process: process_ })
      process_.onData((data) => send('shell-data', { id, data }))
      process_.onExit(({ exitCode, signal }) => {
        if (sessions.get(id)?.generation !== generation) return
        sessions.delete(id)
        send('shell-exit', { id, exitCode, signal })
      })
      return { id, shell: program, cwd, pid: process_.pid }
    },
    write({ id, data }) {
      sessions.get(id)?.process.write(data)
    },
    resize({ id, cols, rows }) {
      sessions.get(id)?.process.resize(Math.max(1, cols | 0), Math.max(1, rows | 0))
    },
    stop({ id }) {
      const session = sessions.get(id)
      sessions.delete(id)
      session?.process.kill()
    },
    /** Ends every shell (the window is closing). */
    stopAll() {
      for (const session of sessions.values()) session.process.kill()
      sessions.clear()
    }
  }
}
