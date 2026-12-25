import { createContext } from 'react'

/** The height a chart has to fill, when what holds it has one (a dashboard tile): it then draws without its frame and title, which the holder has. */
export const ChartFitContext = createContext<number | null>(null)
