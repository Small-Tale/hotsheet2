import { afterEach, describe, expect, it, vi } from 'vitest';

import { createConversationRenderScheduler } from './conversation-render-scheduler';

afterEach(() => vi.useRealTimers());

describe('conversation output render cadence (HS2-0PFQ8V)', () => {
  it('bounds sustained events to one render per interval', () => {
    vi.useFakeTimers();
    const render = vi.fn(),
      scheduler = createConversationRenderScheduler(render, 80);
    for (let index = 0; index < 20; index += 1) {
      scheduler.schedule();
      vi.advanceTimersByTime(10);
    }
    expect(render).toHaveBeenCalledTimes(2);
    vi.advanceTimersByTime(80);
    expect(render).toHaveBeenCalledTimes(3);
    scheduler.schedule();
    scheduler.immediate();
    vi.advanceTimersByTime(80);
    expect(render).toHaveBeenCalledTimes(4);
  });

  it('flushes a pending update once and leaves idle renders alone', () => {
    vi.useFakeTimers();
    const render = vi.fn(),
      scheduler = createConversationRenderScheduler(render);
    scheduler.flush();
    expect(render).not.toHaveBeenCalled();
    scheduler.schedule();
    scheduler.schedule();
    scheduler.flush();
    scheduler.flush();
    vi.advanceTimersByTime(100);
    expect(render).toHaveBeenCalledTimes(1);
    scheduler.immediate();
    expect(render).toHaveBeenCalledTimes(2);
  });
});

describe('deferred conversation renders (HS2-G2AN7J)', () => {
  it('renders a deferred change once within its longer delay', () => {
    vi.useFakeTimers();
    const render = vi.fn(),
      scheduler = createConversationRenderScheduler(render, 80, 1_000);
    for (let index = 0; index < 9; index += 1) {
      scheduler.defer();
      vi.advanceTimersByTime(100);
    }
    expect(render).not.toHaveBeenCalled();
    vi.advanceTimersByTime(100);
    expect(render).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(2_000);
    expect(render).toHaveBeenCalledTimes(1);
  });

  it('lets an earlier scheduled render win over a pending deferral, and the reverse', () => {
    vi.useFakeTimers();
    const render = vi.fn(),
      scheduler = createConversationRenderScheduler(render, 80, 1_000);
    scheduler.defer();
    vi.advanceTimersByTime(10);
    scheduler.schedule();
    vi.advanceTimersByTime(80);
    expect(render).toHaveBeenCalledTimes(1);
    scheduler.schedule();
    scheduler.defer();
    vi.advanceTimersByTime(80);
    expect(render).toHaveBeenCalledTimes(2);
    vi.advanceTimersByTime(1_000);
    expect(render).toHaveBeenCalledTimes(2);
    scheduler.defer();
    scheduler.immediate();
    vi.advanceTimersByTime(1_000);
    expect(render).toHaveBeenCalledTimes(3);
    scheduler.defer();
    scheduler.flush();
    expect(render).toHaveBeenCalledTimes(4);
  });
});
