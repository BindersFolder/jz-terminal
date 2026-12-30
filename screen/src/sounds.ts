/** The scanner's sounds: one for each kind of alert, chosen in this browser. */
export type Sound = "chime" | "ding" | "alarm";
export const SOUND_CHOICES: [string, string][] = [
  ["silent", "Silent"],
  ["chime", "Chime"],
  ["ding", "Ding"],
  ["alarm", "Alarm"],
];
export const soundChoice = (kind: string): string => {
  const v = localStorage.getItem(`sc.sound.${kind}`);
  return SOUND_CHOICES.some(([k]) => k === v) ? (v as string) : "chime";
};
export const setSoundChoice = (kind: string, choice: string): void => localStorage.setItem(`sc.sound.${kind}`, choice);

export const chimes = {
  play(kind: Sound): boolean {
    const AC = (globalThis as any).AudioContext ?? (globalThis as any).webkitAudioContext;
    if (!AC) return false;
    try {
      const ctx = ((chimes as any).ctx ??= new AC());
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      const t = ctx.currentTime;
      if (kind === "alarm") {
        osc.type = "square";
        for (let i = 0; i < 6; i++) osc.frequency.setValueAtTime(i % 2 ? 660 : 990, t + i * 0.15);
        gain.gain.setValueAtTime(0.06, t);
        gain.gain.setValueAtTime(0.0001, t + 0.9);
      } else {
        osc.frequency.value = kind === "ding" ? 1320 : 880;
        gain.gain.setValueAtTime(0.08, t);
        gain.gain.exponentialRampToValueAtTime(0.0001, t + (kind === "ding" ? 0.5 : 0.25));
      }
      osc.connect(gain).connect(ctx.destination);
      osc.start();
      osc.stop(t + (kind === "alarm" ? 0.9 : 0.5));
      return true;
    } catch {
      return false;
    }
  },
};

/** The kind of alert for a stock that meets all five pillars. */
export const FIVE = "all_five";
/** Rings for it once in this browser, however many windows are open; not while the scanner is muted. */
export function ringFive(which: string) {
  const choice = soundChoice(FIVE);
  if (choice === "silent" || localStorage.getItem("sc.hod.sound") === "0" || localStorage.getItem("sc.five.rang") === which) return;
  localStorage.setItem("sc.five.rang", which);
  chimes.play(choice as Sound);
}
