/** The file a call of a file tool is about. The host's tools name the argument `path`; `file_path` was the former runtime's name. */
export function toolFilePath(input: Record<string, unknown> | undefined): string {
  for (const key of ['path', 'file_path']) {
    const value = input?.[key]
    if (typeof value === 'string' && value) return value
  }
  return ''
}
