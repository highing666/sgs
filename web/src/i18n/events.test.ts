import { describe, expect, it } from "vitest";

import type { Seat, ViewEvent } from "../generated/protocol";
import { formatViewEvent } from "./events";
import { RESPOND_REASON_NAMES } from "./prompts";

const seatLabel = (seat: Seat) => `${seat + 1}号位`;

describe("formatViewEvent", () => {
  it("displays revealed Role on PlayerDied with and without killer", () => {
    const withKiller: ViewEvent = {
      type: "PlayerDied",
      seat: 2,
      killer: 0,
      role: "Rebel",
    };
    const textWithKiller = formatViewEvent(withKiller, seatLabel);
    expect(textWithKiller).toContain("3号位");
    expect(textWithKiller).toContain("反贼");
    expect(textWithKiller).toContain("1号位");

    const noKiller: ViewEvent = {
      type: "PlayerDied",
      seat: 5,
      killer: null,
      role: "Renegade",
    };
    const textNoKiller = formatViewEvent(noKiller, seatLabel);
    expect(textNoKiller).toContain("6号位");
    expect(textNoKiller).toContain("内奸");
    expect(textNoKiller).not.toContain("击杀者");
  });

  it("handles GeneralsRevealed cleanly", () => {
    const event: ViewEvent = {
      type: "GeneralsRevealed",
      generals: [0, 1, 2, 3, 4, 5, 6, 7],
      max_hps: [5, 3, 3, 4, 3, 3, 3, 4],
    };
    expect(formatViewEvent(event, seatLabel)).toBe("全体武将明置，对局开始");
  });

  it("returns null for ResponsePassed across all response windows to avoid log noise", () => {
    const samples: ViewEvent[] = [
      {
        type: "ResponsePassed",
        seat: 1,
        reason: "Dying",
        target_seat: 0,
        trick_kind: null,
      },
      {
        type: "ResponsePassed",
        seat: 2,
        reason: "Nullification",
        target_seat: 0,
        trick_kind: "ExNihilo",
      },
      {
        type: "ResponsePassed",
        seat: 3,
        reason: "Hujia",
        target_seat: 0,
        trick_kind: null,
      },
      {
        type: "ResponsePassed",
        seat: 4,
        reason: "Songwei",
        target_seat: 0,
        trick_kind: null,
      },
    ];

    for (const event of samples) {
      expect(formatViewEvent(event, seatLabel)).toBeNull();
    }
  });

  it("exposes localized label for Songwei RespondReason", () => {
    expect(RESPOND_REASON_NAMES.Songwei).toBe("响应【颂威】");
  });
});
