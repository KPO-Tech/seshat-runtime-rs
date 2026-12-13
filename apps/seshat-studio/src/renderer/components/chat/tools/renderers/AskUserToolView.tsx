import { useMemo } from 'react'
import { Check } from '@icon-park/react'
import {
  ASK_CARD_PENDING_CSS,
  ASK_FREE_ANSWER_CSS,
  ASK_HEADER_CSS,
  ASK_ITEM_CSS,
  ASK_ITEM_QUESTION_CSS,
  ASK_NOTE_CSS,
  ASK_PENDING_NOTE_CSS,
  ASK_PILL_CSS,
  ASK_PILLS_CSS,
  ASK_SUMMARY_CSS,
  CodeBox,
  Section,
} from '../common'
import { parseAskUserAnswers, resolveAskUserQuestions } from '../helpers'
import type { ToolViewProps } from '../types'
import { QuestionText } from '../../panels/QuestionText'
import { GenericToolView } from './GenericToolView'
import { useTranslation } from 'react-i18next'

// Read-only: answering an ask_user_question call happens in AskUserPanel,
// docked above the message box (see Conversation.tsx's pendingAskUser).
// This inline card's only jobs are (a) point there while a question is
// actively pending, and (b) once answered, be the permanent Q&A record in
// the transcript - it never renders its own inputs.
export function AskUserToolView({ tool, result, status }: ToolViewProps) {
  const { t } = useTranslation('chat')
  const prompt = tool._prompt
  const questions = useMemo(() => resolveAskUserQuestions(tool.input, prompt), [prompt, tool.input])
  const answers = parseAskUserAnswers(result?.content)

  if (questions.length === 0 && !prompt) {
    return <GenericToolView tool={tool} result={result} status={status} />
  }

  if (status === 'running' && prompt) {
    return (
      <div className={ASK_CARD_PENDING_CSS}>
        <span className={ASK_PENDING_NOTE_CSS}>{t('chat.tools.renderers.askUserToolView.waitingForYourAnswerAbove')}</span>
      </div>
    )
  }

  return (
    <div className={ASK_SUMMARY_CSS}>
      {questions.map((question, index) => {
        const answer = answers.get(question.question) ?? ''
        const labels = question.options.map((option) => option.label)
        // The options the person picked show as pills; words of their own (no option matches) read as their answer, quoted.
        const picked = question.multiSelect
          ? answer.split(',').map((part) => part.trim()).filter(Boolean)
          : answer ? [answer] : []
        const fromOptions = picked.length > 0 && picked.every((part) => labels.includes(part))

        return (
          <div key={`${question.header}-${index}`} className={ASK_ITEM_CSS}>
            {question.header && <div className={ASK_HEADER_CSS}>{question.header}</div>}
            <QuestionText question={question.question} className={ASK_ITEM_QUESTION_CSS} />
            {!answer ? (
              <div className={ASK_NOTE_CSS}>{t('chat.tools.renderers.askUserToolView.noAnswerRecordedYet')}</div>
            ) : fromOptions ? (
              <div className={ASK_PILLS_CSS}>
                {picked.map((part) => (
                  <span key={part} className={ASK_PILL_CSS}>
                    <Check size={11} />
                    <span className="truncate">{part}</span>
                  </span>
                ))}
              </div>
            ) : (
              <div className={ASK_FREE_ANSWER_CSS}>“{answer}”</div>
            )}
          </div>
        )
      })}

      {status === 'running' && !result?.content && !prompt && (
        <div className={ASK_NOTE_CSS}>{t('chat.tools.renderers.askUserToolView.waitingForTheUserResponse')}</div>
      )}

      {status === 'failed' && result?.content && (
        <Section label={t('chat.tools.renderers.askUserToolView.error')}>
          <CodeBox content={result.content} variant="error" copyable />
        </Section>
      )}
    </div>
  )
}
