// Statistics behind the analysis charts (phase 32, A5): pure functions, no drawing, tested apart.

const clean = (values: number[]): number[] => values.filter(Number.isFinite).sort((a, b) => a - b)

/** The quantile p (0..1) of sorted values, by linear interpolation between ranks (the usual "type 7" of R and numpy). */
export function quantile(sorted: number[], p: number): number {
  if (sorted.length === 0) return NaN
  const at = (sorted.length - 1) * Math.min(1, Math.max(0, p))
  const low = Math.floor(at)
  const high = Math.ceil(at)
  return sorted[low] + (sorted[high] - sorted[low]) * (at - low)
}

export type Box = { n: number; min: number; q1: number; median: number; q3: number; max: number; mean: number; low: number; high: number; outliers: number[] }

/** The five numbers of a box plot; the whiskers stop at the last value within 1.5 times the box of it, the others are outliers. */
export function boxStats(values: number[]): Box | null {
  const sorted = clean(values)
  if (sorted.length === 0) return null
  const q1 = quantile(sorted, 0.25)
  const q3 = quantile(sorted, 0.75)
  const reach = 1.5 * (q3 - q1)
  const inside = sorted.filter((v) => v >= q1 - reach && v <= q3 + reach)
  return {
    n: sorted.length,
    min: sorted[0],
    q1,
    median: quantile(sorted, 0.5),
    q3,
    max: sorted[sorted.length - 1],
    mean: sorted.reduce((sum, v) => sum + v, 0) / sorted.length,
    low: inside[0],
    high: inside[inside.length - 1],
    outliers: sorted.filter((v) => v < q1 - reach || v > q3 + reach)
  }
}

/** The empirical distribution function: for each distinct value, the share of values at or below it. */
export function ecdf(values: number[]): Array<[number, number]> {
  const sorted = clean(values)
  const points: Array<[number, number]> = []
  sorted.forEach((value, index) => {
    if (index + 1 < sorted.length && sorted[index + 1] === value) return
    points.push([value, (index + 1) / sorted.length])
  })
  return points
}

/** The inverse of the standard normal distribution (Acklam's rational approximation, relative error about 1e-9). */
export function normalQuantile(p: number): number {
  if (!(p > 0 && p < 1)) return p <= 0 ? -Infinity : Infinity
  const a = [-3.969683028665376e1, 2.209460984245205e2, -2.759285104469687e2, 1.38357751867269e2, -3.066479806614716e1, 2.506628277459239]
  const b = [-5.447609879822406e1, 1.615858368580409e2, -1.556989798598866e2, 6.680131188771972e1, -1.328068155288572e1]
  const c = [-7.784894002430293e-3, -3.223964580411365e-1, -2.400758277161838, -2.549732539343734, 4.374664141464968, 2.938163982698783]
  const d = [7.784695709041462e-3, 3.224671290700398e-1, 2.445134137142996, 3.754408661907416]
  const split = 0.02425
  if (p < split) {
    const q = Math.sqrt(-2 * Math.log(p))
    return (((((c[0] * q + c[1]) * q + c[2]) * q + c[3]) * q + c[4]) * q + c[5]) / ((((d[0] * q + d[1]) * q + d[2]) * q + d[3]) * q + 1)
  }
  if (p > 1 - split) return -normalQuantile(1 - p)
  const q = p - 0.5
  const r = q * q
  return ((((((a[0] * r + a[1]) * r + a[2]) * r + a[3]) * r + a[4]) * r + a[5]) * q) / (((((b[0] * r + b[1]) * r + b[2]) * r + b[3]) * r + b[4]) * r + 1)
}

/** A normal Q-Q plot: the sorted values against the normal quantiles at (i - 0.5) / n, and the line through the quartiles. */
export function qqPoints(values: number[]): { points: Array<[number, number]>; line: [[number, number], [number, number]] | null } {
  const sorted = clean(values)
  const n = sorted.length
  const points = sorted.map((value, index): [number, number] => [normalQuantile((index + 0.5) / n), value])
  if (n < 4) return { points, line: null }
  const [t1, t3] = [normalQuantile(0.25), normalQuantile(0.75)]
  const [s1, s3] = [quantile(sorted, 0.25), quantile(sorted, 0.75)]
  const slope = (s3 - s1) / (t3 - t1)
  const intercept = s1 - slope * t1
  const ends = [points[0][0], points[n - 1][0]]
  return { points, line: [[ends[0], intercept + slope * ends[0]], [ends[1], intercept + slope * ends[1]]] }
}

/** A Gaussian kernel density estimate at `count` evenly spaced places over [from, to]; Silverman's rule gives the bandwidth. */
export function kde(values: number[], from: number, to: number, count = 64): Array<[number, number]> {
  const data = clean(values)
  const n = data.length
  if (n < 2 || !(to > from)) return []
  const mean = data.reduce((sum, v) => sum + v, 0) / n
  const sd = Math.sqrt(data.reduce((sum, v) => sum + (v - mean) ** 2, 0) / (n - 1))
  const spread = Math.min(sd, (quantile(data, 0.75) - quantile(data, 0.25)) / 1.34) || sd || 1
  const h = 0.9 * spread * n ** -0.2
  return Array.from({ length: count }, (_, i): [number, number] => {
    const x = from + ((to - from) * i) / (count - 1)
    const density = data.reduce((sum, v) => sum + Math.exp(-0.5 * ((x - v) / h) ** 2), 0) / (n * h * Math.sqrt(2 * Math.PI))
    return [x, density]
  })
}
