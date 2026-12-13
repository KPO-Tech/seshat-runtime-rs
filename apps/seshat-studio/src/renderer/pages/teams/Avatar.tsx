// A member's face: its initial on a color of its own, the same wherever it is drawn.

/** A hue that stays with an id. */
function hue(id: string): number {
  let sum = 0
  for (const letter of id) sum = (sum * 31 + letter.charCodeAt(0)) % 360
  return sum
}

const SIZES = { sm: 'size-6 text-[11px]', md: 'size-8 text-[13px]', lg: 'size-9 text-[14px]' }

export function Avatar({ id, name, size = 'md' }: { id: string; name: string; size?: keyof typeof SIZES }) {
  const color = hue(id)
  return (
    <span
      aria-hidden="true"
      className={`flex shrink-0 items-center justify-center rounded-full font-semibold uppercase ${SIZES[size]}`}
      style={{ background: `hsl(${color} 55% 55% / 0.18)`, color: `hsl(${color} 55% 52%)` }}
    >
      {Array.from(name.trim())[0] ?? '?'}
    </span>
  )
}
