/** Git's branch, as editors draw it: beside the branch under the composer, and on the Files panel's top line. */
export function GitBranchIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" className="shrink-0">
      <circle cx="4" cy="3.5" r="1.6" /><circle cx="4" cy="12.5" r="1.6" /><circle cx="12" cy="6" r="1.6" />
      <path d="M4 5.1v5.8M12 7.6c0 2.4-3 2.4-6.4 4" />
    </svg>
  )
}
