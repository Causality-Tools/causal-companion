// S437: the stage stops drawing once nothing on it moves, and draws again as soon as something does.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { REST_AFTER, REST_FRAMES, stageRest } from "./stageRest";

const loop = { pauseAnimation: vi.fn(), resumeAnimation: vi.fn() };
let moving = false;
const draw = (rest: ReturnType<typeof stageRest>) => {
  for (let i = 0; i < REST_FRAMES; i++) rest.drew();
};

beforeEach(() => {
  vi.useFakeTimers();
  vi.clearAllMocks();
  moving = false;
});
afterEach(() => vi.useRealTimers());

describe("the stage at rest (S437)", () => {
  it("pauses the library's loop once nothing has woken it for a while, and goes on from the next wake", () => {
    const rest = stageRest(() => loop, () => moving);
    rest.wake();
    draw(rest);
    vi.advanceTimersByTime(REST_AFTER - 1);
    expect(loop.pauseAnimation).not.toHaveBeenCalled();
    vi.advanceTimersByTime(2);
    expect(loop.pauseAnimation).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(60_000);
    expect(vi.getTimerCount()).toBe(0);

    loop.resumeAnimation.mockClear();
    rest.wake();
    expect(loop.resumeAnimation).toHaveBeenCalledTimes(1);
  });

  it("waits for the last wake, and for as long as that one said it would take", () => {
    const rest = stageRest(() => loop, () => moving);
    rest.wake();
    vi.advanceTimersByTime(REST_AFTER / 2);
    rest.wake(900);
    draw(rest);
    vi.advanceTimersByTime(900 + REST_AFTER - 1);
    expect(loop.pauseAnimation).not.toHaveBeenCalled();
    vi.advanceTimersByTime(2);
    expect(loop.pauseAnimation).toHaveBeenCalledTimes(1);
  });

  it("never rests while the layout is still moving, nor before what woke it has been drawn", () => {
    const rest = stageRest(() => loop, () => moving);
    moving = true;
    rest.wake();
    draw(rest);
    vi.advanceTimersByTime(REST_AFTER * 5);
    expect(loop.pauseAnimation).not.toHaveBeenCalled();
    moving = false;
    vi.advanceTimersByTime(REST_AFTER);
    expect(loop.pauseAnimation).toHaveBeenCalledTimes(1);

    rest.wake();
    vi.advanceTimersByTime(REST_AFTER * 5);
    expect(loop.pauseAnimation).toHaveBeenCalledTimes(1);
    draw(rest);
    vi.advanceTimersByTime(REST_AFTER);
    expect(loop.pauseAnimation).toHaveBeenCalledTimes(2);
  });

  it("wakes once when the frame the library draws at once itself moves the camera, which wakes it again", () => {
    let depth = 0;
    const rest: ReturnType<typeof stageRest> = stageRest(
      () => ({
        resumeAnimation: () => {
          depth += 1;
          if (depth < 5) rest.wake();
        },
      }),
      () => moving,
    );
    rest.wake();
    expect(depth).toBe(1);
  });

  it("looks at nothing more once the view has closed", () => {
    const rest = stageRest(() => loop, () => moving);
    rest.wake();
    rest.stop();
    vi.advanceTimersByTime(REST_AFTER * 5);
    expect(loop.pauseAnimation).not.toHaveBeenCalled();
  });
});
