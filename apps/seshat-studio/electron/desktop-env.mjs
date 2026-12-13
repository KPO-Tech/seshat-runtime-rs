// The PATH a program started from the desktop lacks (14.23f).
//
// A program started from a launcher or an icon does not read .bashrc or .zshrc: its PATH is the session's short one, without ~/.local/bin,
// ~/.cargo/bin, a version manager's folders or Snap's. Everything Studio starts (git, code, llama-server, a language server, a browser) is
// looked for there, so they would seem missing. The fix is the one fix-path-env makes: ask the person's login shell for its PATH and add what
// is missing. Run before the host starts, which inherits it. (Ported from the Tauri shell's `desktop_env.rs`.)
import { spawnSync } from 'node:child_process'
import { existsSync, statSync } from 'node:fs'
import { delimiter, join } from 'node:path'

/** How long the login shell may take (a heavy .zshrc can), in milliseconds. */
const SHELL_TIMEOUT = 5000
/** Printed around the PATH, because an interactive shell prints its own lines (a banner, a message of a plugin). */
const MARK = '__SESHAT_PATH__'

const isDirectory = (path) => {
  try {
    return statSync(path).isDirectory()
  } catch {
    return false
  }
}

/** Folders programs live in that a desktop session often leaves out, added when they exist and the login shell did not say. */
export function usualFolders(home) {
  const folders = ['/usr/local/bin', '/snap/bin']
  if (home) folders.push(join(home, '.local/bin'), join(home, '.cargo/bin'))
  return folders
}

/** What the shell printed between the two marks. */
export function betweenMarks(output) {
  const first = output.indexOf(MARK)
  if (first < 0) return null
  const rest = output.slice(first + MARK.length)
  const second = rest.indexOf(MARK)
  if (second < 0) return null
  const path = rest.slice(0, second).trim()
  return path || null
}

/** `current`, then the entries of `login` and the `extra` folders it does not have yet; an empty entry is dropped, each folder appears once. */
export function merged(current, login, extra) {
  const folders = []
  const add = (folder) => {
    if (folder && !folders.includes(folder)) folders.push(folder)
  }
  for (const folder of (current ?? '').split(delimiter)) add(folder)
  for (const folder of (login ?? '').split(delimiter)) add(folder)
  for (const folder of extra) if (isDirectory(folder)) add(folder)
  return folders.join(delimiter)
}

function loginShellPath(shell, home) {
  // The script is the shell's own argument, not built from anything read: nothing here comes from outside.
  const script = `printf '%s%s%s' '${MARK}' "$PATH" '${MARK}'`
  // In a session of its own (setsid, from util-linux) the shell has no terminal to take: an interactive shell that finds itself in the
  // background of one stops, and would wait for the timeout.
  const [program, args] = existsSync('/usr/bin/setsid') || existsSync('/bin/setsid') ? ['setsid', [shell]] : [shell, []]
  const result = spawnSync(program, [...args, '-ilc', script], {
    env: home ? { ...process.env, HOME: home } : process.env,
    stdio: ['ignore', 'pipe', 'ignore'],
    timeout: SHELL_TIMEOUT,
    encoding: 'utf8'
  })
  return result.status === 0 ? betweenMarks(result.stdout ?? '') : null
}

/** Adds to this process's PATH what the login shell and the usual folders have. Nothing on Windows. */
export function fixPath() {
  if (process.platform === 'win32') return
  const home = process.env.HOME || undefined
  const shell = process.env.SHELL || '/bin/sh'
  process.env.PATH = merged(process.env.PATH, loginShellPath(shell, home), usualFolders(home))
}
