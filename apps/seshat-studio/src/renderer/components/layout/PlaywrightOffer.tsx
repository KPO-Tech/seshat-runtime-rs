import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Close } from "@icon-park/react";
import {
  answerPlaywrightOffer,
  downloadPercent,
  fetchPlaywright,
  installPlaywright,
  type PlaywrightStatus,
} from "@renderer/components/config/browser/playwrightApi";
import { playwrightWords } from "@renderer/components/config/browser/playwrightWords";
import { native } from "@renderer/native";

type Phase = "offer" | "installing" | "done" | "failed";

/** What the engine is about, drawn with the app's own colours: a page, the agent's cursor on it, and three things it does there. */
function Visual() {
  const { t } = useTranslation("config");
  const abilities = ["read", "act", "answer"] as const;
  return (
    <div
      className="grid grid-cols-[1.15fr_1fr] items-center gap-5 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-root)] p-4"
      aria-hidden="true"
    >
      <div className="grid grid-cols-[38px_1fr] gap-1.5">
        <div className="grid content-start gap-1.5 rounded-lg border border-[var(--border-soft)] bg-[var(--surface-panel)] p-1.5">
          <div className="h-1.5 rounded-full bg-[var(--accent-primary)]" />
          <div className="h-1.5 rounded-full bg-[var(--border-strong)]" />
          <div className="h-1.5 w-3/4 rounded-full bg-[var(--border-soft)]" />
          <div className="mt-2 h-1.5 rounded-full bg-[var(--border-strong)]" />
          <div className="h-1.5 w-2/3 rounded-full bg-[var(--border-soft)]" />
        </div>
        <div className="overflow-hidden rounded-lg border border-[var(--border-soft)] bg-[var(--surface-panel)]">
          <div className="flex items-center gap-1.5 border-b border-[var(--border-soft)] px-2.5 py-1.5">
            <span className="size-2 rounded-full bg-[var(--border-strong)]" />
            <span className="size-2 rounded-full bg-[var(--border-strong)]" />
            <span className="size-2 rounded-full bg-[var(--border-strong)]" />
            <span className="ml-2 h-3.5 flex-1 rounded-full bg-[var(--surface-hover)] px-2 text-[9px] leading-[14px] text-[var(--text-muted)]">
              https://shop.example/order
            </span>
          </div>
          <div className="relative grid gap-2 px-3 py-3">
            <div className="h-2 w-2/3 rounded-full bg-[var(--border-strong)]" />
            <div className="h-2 w-5/6 rounded-full bg-[var(--border-soft)]" />
            <div className="h-6 rounded-md border border-[var(--border-strong)] bg-[var(--surface-root)] px-2 text-[10px] leading-6 text-[var(--text-muted)]">
              Ana Diallo
            </div>
            <div className="mt-1 flex items-center gap-2">
              <div className="h-6 w-20 rounded-md bg-[var(--accent-primary)]" />
              <div className="h-2 w-12 rounded-full bg-[var(--border-soft)]" />
            </div>
            <svg
              className="absolute bottom-1.5 left-[62px] drop-shadow"
              width="22"
              height="22"
              viewBox="0 0 24 24"
              fill="var(--text-primary)"
              stroke="var(--surface-panel)"
              strokeWidth="1.5"
            >
              <path d="M5 3l14 8-6 1.8L10.5 19z" />
            </svg>
          </div>
        </div>
      </div>
      <ul className="m-0 grid list-none gap-3 p-0">
        {abilities.map((ability, index) => (
          <li key={ability} className="flex items-start gap-2.5">
            <span className="flex size-5 shrink-0 items-center justify-center rounded-full bg-[var(--accent-primary)] text-[11px] font-semibold text-white">
              {index + 1}
            </span>
            <span className="grid gap-0.5">
              <span className="text-[13px] font-semibold text-[var(--text-primary)]">
                {t(`playwright.offer.${ability}`)}
              </span>
              <span className="text-[12px] leading-[1.45] text-[var(--text-muted)]">
                {t(`playwright.offer.${ability}Text`)}
              </span>
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** When the app opens, once: offers to set up the Playwright browser, says what it does and what it costs, and installs it in the background if the person agrees. */
export function PlaywrightOffer() {
  const { t } = useTranslation("config");
  const [status, setStatus] = useState<PlaywrightStatus | null>(null);
  const [phase, setPhase] = useState<Phase | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const next = await fetchPlaywright();
      setStatus(next);
      return next;
    } catch {
      return null;
    }
  }, []);

  // At opening: the offer is made only when the host says it has not been answered.
  useEffect(() => {
    let cancelled = false;
    void refresh().then((next) => {
      if (!cancelled && next?.offer) setPhase("offer");
    });
    return () => {
      cancelled = true;
    };
  }, [refresh]);

  // While it installs, its progress is read again; its end changes what the card says.
  useEffect(() => {
    if (phase !== "installing") return;
    const timer = window.setInterval(() => {
      void refresh().then((next) => {
        if (!next) return;
        if (next.install.state === "done") setPhase("done");
        else if (next.install.state === "failed") {
          setError(next.install.error);
          setPhase("failed");
        }
      });
    }, 1500);
    return () => window.clearInterval(timer);
  }, [phase, refresh]);

  const close = useCallback(() => setPhase(null), []);

  const decline = useCallback(async () => {
    await answerPlaywrightOffer().catch(() => undefined);
    close();
  }, [close]);

  async function install() {
    setError(null);
    setPhase("installing");
    try {
      setStatus(await installPlaywright());
    } catch (err) {
      setError(err instanceof Error ? err.message : t("playwright.failed"));
      setPhase("failed");
    }
  }

  useEffect(() => {
    if (!phase) return;
    function onKey(event: KeyboardEvent) {
      if (event.key !== "Escape") return;
      if (phase === "offer") void decline();
      else close();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [phase, decline, close]);

  if (!phase || !status) return null;

  const download = (status.node ? 0 : 40) + (status.browser ? 0 : 150);
  const step = status.install.step;
  const percent = step === "node" ? downloadPercent(status.install) : 0;

  return (
    <div className="fixed inset-0 z-[1390] flex items-center justify-center bg-black/55 p-6">
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("playwright.offer.title")}
        className="flex max-h-full w-full max-w-[620px] flex-col overflow-hidden rounded-2xl border border-[var(--border-soft)] bg-[var(--surface-panel)] shadow-[0_30px_80px_rgba(0,0,0,0.45)]"
      >
        <header className="flex items-start justify-between gap-4 px-6 pb-2 pt-5">
          <div className="min-w-0">
            <span className="text-[11px] font-semibold uppercase tracking-[0.14em] text-[var(--accent-text)]">
              {t("playwright.offer.kicker")}
            </span>
            <h2 className="m-0 mt-1 text-[19px] font-semibold leading-tight text-[var(--text-primary)]">
              {t("playwright.offer.title")}
            </h2>
          </div>
          <button
            type="button"
            aria-label={t("playwright.offer.close")}
            onClick={() => (phase === "offer" ? void decline() : close())}
            className="flex size-7 shrink-0 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]"
          >
            <Close theme="outline" size={15} />
          </button>
        </header>

        <div className="grid gap-4 overflow-y-auto px-6 pb-4 pt-2">
          <p className="m-0 text-[13.5px] leading-[1.6] text-[var(--text-secondary)]">
            {t("playwright.offer.intro")}
          </p>
          <Visual />
          {phase === "offer" && (
            <p className="m-0 text-[12px] leading-[1.55] text-[var(--text-muted)]">
              {download === 0
                ? t("playwright.offer.costNone")
                : t("playwright.offer.cost", { size: download })}{" "}
              {playwrightWords(Boolean(native?.browser), Boolean(status.browser)).ownWindow &&
                `${t(status.browser ? "playwright.offer.ownBrowser" : "playwright.offer.ownBrowserMissing")} `}
              {t("playwright.offer.removable")}
            </p>
          )}
          {phase === "installing" && (
            <div className="grid gap-2">
              <div className="flex items-center justify-between gap-3 text-[12px] text-[var(--text-muted)]">
                <span>
                  {t(`playwright.step.${step || "node"}`, {
                    defaultValue: step,
                  })}
                </span>
                {step === "node" && <span>{Math.round(percent)}%</span>}
              </div>
              <div className="h-1.5 overflow-hidden rounded-full bg-[var(--border-soft)]">
                <div
                  className="h-full rounded-full bg-[var(--accent-primary)] transition-[width]"
                  style={{
                    width: step === "node" ? `${percent}%` : "100%",
                    opacity: step === "node" ? 1 : 0.5,
                  }}
                />
              </div>
              <p className="m-0 text-[12px] text-[var(--text-muted)]">
                {t("playwright.offer.background")}
              </p>
            </div>
          )}
          {phase === "done" && (
            <p className="m-0 rounded-xl border border-[var(--accent-success)]/35 px-4 py-3 text-[13px] font-semibold text-[var(--accent-success)]">
              {t("playwright.offer.done")}
            </p>
          )}
          {phase === "failed" && (
            <p className="m-0 rounded-xl border border-[var(--accent-danger)]/40 px-4 py-3 text-[13px] text-[var(--accent-danger)]">
              {error ?? t("playwright.failed")}
            </p>
          )}
        </div>

        <footer className="flex items-center justify-end gap-2 border-t border-[var(--border-soft)] px-6 py-3.5">
          {phase === "offer" && (
            <>
              <button
                type="button"
                onClick={() => void decline()}
                className="h-9 cursor-pointer rounded-xl border border-[var(--border-soft)] bg-transparent px-4 text-[13px] text-[var(--text-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--text-primary)]"
              >
                {t("playwright.offer.later")}
              </button>
              <button
                type="button"
                onClick={() => void install()}
                className="h-9 cursor-pointer rounded-xl border-0 bg-[var(--accent-primary)] px-5 text-[13px] font-semibold text-app-on-primary hover:brightness-110"
              >
                {t("playwright.offer.install")}
              </button>
            </>
          )}
          {phase === "installing" && (
            <button
              type="button"
              onClick={close}
              className="h-9 cursor-pointer rounded-xl border border-[var(--border-soft)] bg-transparent px-4 text-[13px] text-[var(--text-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--text-primary)]"
            >
              {t("playwright.offer.keepWorking")}
            </button>
          )}
          {phase === "failed" && (
            <>
              <button
                type="button"
                onClick={close}
                className="h-9 cursor-pointer rounded-xl border border-[var(--border-soft)] bg-transparent px-4 text-[13px] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              >
                {t("playwright.offer.later")}
              </button>
              <button
                type="button"
                onClick={() => void install()}
                className="h-9 cursor-pointer rounded-xl border-0 bg-[var(--accent-primary)] px-5 text-[13px] font-semibold text-app-on-primary hover:brightness-110"
              >
                {t("playwright.offer.retry")}
              </button>
            </>
          )}
          {phase === "done" && (
            <button
              type="button"
              onClick={close}
              className="h-9 cursor-pointer rounded-xl border-0 bg-[var(--accent-primary)] px-5 text-[13px] font-semibold text-app-on-primary hover:brightness-110"
            >
              {t("playwright.offer.gotIt")}
            </button>
          )}
        </footer>
      </div>
    </div>
  );
}
