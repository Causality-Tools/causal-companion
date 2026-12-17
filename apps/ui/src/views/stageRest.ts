/** The drawing loop of the library that draws the stage, as far as this needs it. */
export type Loop = { pauseAnimation?: () => unknown; resumeAnimation?: () => unknown };

/** How long the stage goes on drawing once nothing has asked it to, so that whatever eases has come to its end. */
export const REST_AFTER = 1200;
/** Frames drawn since the last wake before the stage may rest, so a page too busy to draw never rests on an old picture. */
export const REST_FRAMES = 3;

/**
 * Lets the stage rest (S437): the library draws its scene again on every frame for as long as the view is open,
 * moving or not, which keeps a processor core busy over a picture that does not change. Here the loop is paused
 * once nothing has woken it for a while, and goes on again from the next wake. `moving` says the stage has
 * something under way that no wake can time, such as a layout not yet settled: it never rests meanwhile.
 */
export function stageRest(loop: () => Loop | undefined, moving: () => boolean) {
  let until = 0;
  let frames = 0;
  let timer: ReturnType<typeof setTimeout> | null = null;
  const look = () => {
    timer = null;
    const left = until - performance.now();
    if (left > 0) return void (timer = setTimeout(look, left));
    if (moving() || frames < REST_FRAMES) return void (timer = setTimeout(look, REST_AFTER));
    loop()?.pauseAnimation?.();
  };
  return {
    /** Something changed, or is about to for the next `time` milliseconds: the stage draws. */
    wake(time = 0) {
      until = Math.max(until, performance.now() + time + REST_AFTER);
      frames = 0;
      if (timer !== null) return;
      // Awake before the loop goes on: it draws a frame at once, and a camera moved by that frame wakes the stage again.
      timer = setTimeout(look, time + REST_AFTER);
      loop()?.resumeAnimation?.();
    },
    /** A frame was drawn. */
    drew() {
      frames += 1;
    },
    /** The view is closing: nothing is looked at again. */
    stop() {
      if (timer !== null) clearTimeout(timer);
      timer = null;
    },
  };
}
