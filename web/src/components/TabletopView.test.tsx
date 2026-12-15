import React, { isValidElement, type ReactElement, type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type {
  PlayerView,
  RoomPublicState,
  Seat,
  SeatPublicView,
  ViewEvent,
} from "../generated/protocol";
import { useRoomStore } from "../store/useRoomStore";
import { useTableStore } from "../store/useTableStore";

const hookRuntime = {
  cursor: 0,
  slots: [] as unknown[],
  pendingEffects: [] as Array<() => void>,
};

function resetHookRuntime() {
  hookRuntime.cursor = 0;
  hookRuntime.slots = [];
  hookRuntime.pendingEffects = [];
}

function depsEqual(
  prev: readonly unknown[] | undefined,
  next: readonly unknown[] | undefined,
): boolean {
  if (!prev || !next || prev.length !== next.length) {
    return false;
  }
  for (let i = 0; i < prev.length; i += 1) {
    if (!Object.is(prev[i], next[i])) {
      return false;
    }
  }
  return true;
}

function mockUseState<T>(initial?: T) {
  const idx = hookRuntime.cursor++;
  if (idx >= hookRuntime.slots.length) {
    hookRuntime.slots[idx] = initial;
  }
  return [hookRuntime.slots[idx] as T, () => {}] as [
    T,
    React.Dispatch<React.SetStateAction<T>>,
  ];
}

function mockUseRef<T>(initial: T) {
  const idx = hookRuntime.cursor++;
  if (idx >= hookRuntime.slots.length) {
    hookRuntime.slots[idx] = { current: initial };
  }
  return hookRuntime.slots[idx] as React.RefObject<T>;
}

function mockUseEffect(fn: () => void, deps?: readonly unknown[]) {
  const idx = hookRuntime.cursor++;
  const prevDeps = hookRuntime.slots[idx] as readonly unknown[] | undefined;
  if (idx >= hookRuntime.slots.length || !depsEqual(prevDeps, deps)) {
    hookRuntime.slots[idx] = deps;
    hookRuntime.pendingEffects.push(fn);
  }
}

vi.mock("react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("react")>();
  return {
    ...actual,
    useState: mockUseState,
    useRef: mockUseRef,
    useEffect: mockUseEffect,
  };
});

import { TabletopView } from "./TabletopView";

function installHookSpies() {
  vi.spyOn(React, "useSyncExternalStore").mockImplementation(
    (_subscribe, getSnapshot) => getSnapshot(),
  );
  vi.spyOn(React, "useCallback").mockImplementation((fn) => fn);
  vi.spyOn(React, "useDebugValue").mockImplementation(() => {});
}

interface FakeScrollContainer {
  scrollTop: number;
  scrollHeight: number;
}

function findElement(
  node: ReactNode,
  predicate: (el: ReactElement<Record<string, unknown>>) => boolean,
): ReactElement<Record<string, unknown>> | null {
  if (Array.isArray(node)) {
    for (const child of node) {
      const found = findElement(child, predicate);
      if (found) return found;
    }
    return null;
  }
  if (!isValidElement(node)) {
    return null;
  }
  const el = node as ReactElement<Record<string, unknown>>;
  if (predicate(el)) {
    return el;
  }
  if (el.props.children !== undefined) {
    return findElement(el.props.children as ReactNode, predicate);
  }
  return null;
}

function renderTabletop(scrollContainer: FakeScrollContainer) {
  hookRuntime.cursor = 0;
  hookRuntime.pendingEffects = [];

  const tree = TabletopView();

  // Commit phase: attach ref on the scrollable container inside [data-testid="battle-log"]
  const aside = findElement(
    tree,
    (el) => el.props["data-testid"] === "battle-log",
  );
  if (aside) {
    const scrollEl = findElement(aside, (el) => {
      const ref = el.props.ref;
      return ref !== null && typeof ref === "object" && "current" in ref;
    });
    if (scrollEl) {
      (scrollEl.props.ref as { current: unknown }).current = scrollContainer;
    }
  }

  for (const runEffect of hookRuntime.pendingEffects) {
    runEffect();
  }

  return tree;
}

function makeRoom(): RoomPublicState {
  return {
    room_id: "room-log-scroll",
    phase: "Playing",
    host_member_id: "m-1",
    max_humans: 8,
    settings: {
      ai_preset: "Standard",
      ai_max_think_ms: 2500,
      ai_min_step_delay_ms: 500,
      human_turn_timeout_secs: null,
    },
    members: [
      {
        member_id: "m-1",
        nickname: "甄姬",
        online: true,
        is_host: true,
        seat: 0,
        ai_takeover: false,
      },
    ],
  };
}

function makeSeat(seat: Seat): SeatPublicView {
  return {
    seat,
    general: seat === 0 ? 4 : 0,
    kingdom: "Wei",
    gender: seat === 0 ? "Female" : "Male",
    hp: 3,
    max_hp: 3,
    alive: true,
    hand_count: 4,
    equips: {
      weapon: null,
      armor: null,
      offensive_horse: null,
      defensive_horse: null,
    },
    judge_zone: [],
    special_piles: [],
    chained: false,
    turned_over: false,
    drunk: false,
    skills_sealed: false,
    hand_cards_banned: false,
    max_hand_size: 3,
    role: seat === 0 ? "Lord" : null,
    distance_from_me: seat === 0 ? 0 : 1,
    in_my_attack_range: seat !== 0,
  };
}

function makeView(frameSeq = 1): PlayerView {
  return {
    match_id: 1,
    frame_seq: frameSeq,
    turn_count: 1,
    round: 1,
    status: "Playing",
    result: null,
    active_turn_seat: 0,
    active_phase: "Play",
    draw_pile_count: 100,
    discard_pile_count: 0,
    discard_pile_top: [],
    processing_zone: [],
    active_decision: null,
    seats: [
      makeSeat(0),
      makeSeat(1),
      makeSeat(2),
      makeSeat(3),
      makeSeat(4),
      makeSeat(5),
      makeSeat(6),
      makeSeat(7),
    ],
    viewer_seat: 0,
    my_role: "Lord",
    my_hand: [],
    my_prompt: null,
  };
}

function makeTurnEvents(count: number, startTurn = 1): ViewEvent[] {
  return Array.from({ length: count }, (_, i) => ({
    type: "TurnStarted",
    seat: (i % 8) as Seat,
    turn_count: startTurn + i,
  }));
}

describe("TabletopView battle log auto-scroll", () => {
  beforeEach(() => {
    resetHookRuntime();
    installHookSpies();
    useTableStore.getState().resetTable();
    useRoomStore.setState({
      room: makeRoom(),
      myMemberId: "m-1",
    });
  });

  afterEach(() => {
    resetHookRuntime();
    vi.restoreAllMocks();
    useTableStore.getState().resetTable();
    useRoomStore.setState({ room: null, myMemberId: null });
  });

  it("continues auto-scrolling to the latest entry after battleLog reaches the 400-entry cap", () => {
    const scrollEl: FakeScrollContainer = { scrollTop: 0, scrollHeight: 4000 };

    // Fill battleLog to the exact 400-entry ring-buffer cap.
    useTableStore
      .getState()
      .applyGameFrame("match-1", makeView(1), makeTurnEvents(400, 1), null);
    expect(useTableStore.getState().battleLog).toHaveLength(400);

    renderTabletop(scrollEl);
    expect(scrollEl.scrollTop).toBe(4000);

    // Append a new event once the ring buffer is full: array length stays 400,
    // oldest entry is evicted, newest entry has id 401.
    scrollEl.scrollHeight = 4040;
    useTableStore
      .getState()
      .applyGameFrame("match-1", makeView(2), makeTurnEvents(1, 401), null);
    expect(useTableStore.getState().battleLog).toHaveLength(400);
    expect(useTableStore.getState().battleLog[399].id).toBe(401);

    renderTabletop(scrollEl);
    expect(scrollEl.scrollTop).toBe(4040);

    // Append another batch past the cap: still auto-scrolls on constant length 400.
    scrollEl.scrollHeight = 4120;
    useTableStore
      .getState()
      .applyGameFrame("match-1", makeView(3), makeTurnEvents(3, 402), null);
    expect(useTableStore.getState().battleLog).toHaveLength(400);
    expect(useTableStore.getState().battleLog[399].id).toBe(404);

    renderTabletop(scrollEl);
    expect(scrollEl.scrollTop).toBe(4120);
  });

  it("does not override user scroll position when a frame adds no log entries", () => {
    const scrollEl: FakeScrollContainer = { scrollTop: 0, scrollHeight: 4000 };

    useTableStore
      .getState()
      .applyGameFrame("match-1", makeView(1), makeTurnEvents(400, 1), null);
    renderTabletop(scrollEl);
    expect(scrollEl.scrollTop).toBe(4000);

    // User scrolls up to inspect older entries; a frame with only filtered/empty events arrives.
    scrollEl.scrollTop = 1200;
    useTableStore.getState().applyGameFrame(
      "match-1",
      makeView(2),
      [
        {
          type: "ResponsePassed",
          seat: 1,
          reason: "Dying",
          target_seat: 0,
          trick_kind: null,
        },
      ],
      null,
    );
    renderTabletop(scrollEl);
    expect(scrollEl.scrollTop).toBe(1200);
  });

  it("re-triggers auto-scroll when a new match starts even if the newest entry id matches", () => {
    const scrollEl: FakeScrollContainer = { scrollTop: 0, scrollHeight: 200 };

    useTableStore
      .getState()
      .applyGameFrame("match-1", makeView(1), makeTurnEvents(3, 1), null);
    renderTabletop(scrollEl);
    expect(scrollEl.scrollTop).toBe(200);

    // User had scrolled up before switching to a new match whose first frame also emits 3 events (latest id = 3).
    scrollEl.scrollTop = 40;
    scrollEl.scrollHeight = 240;
    useTableStore
      .getState()
      .applyGameFrame("match-2", makeView(1), makeTurnEvents(3, 1), null);
    renderTabletop(scrollEl);
    expect(scrollEl.scrollTop).toBe(240);
  });
});
