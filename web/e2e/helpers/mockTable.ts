import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import type { Page, WebSocketRoute } from "@playwright/test";

import type {
  Action,
  CardId,
  CardKind,
  CardView,
  ClientMessage,
  DraftingPublicState,
  PlayerView,
  Prompt,
  RoomPublicState,
  Seat,
  SeatPublicView,
  ServerMessage,
  SkillId,
  Suit,
  UsableSkillHint,
  ViewEvent,
} from "../../src/generated/protocol";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const webDistDir = path.resolve(__dirname, "../../dist");

const MIME_TYPES: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".json": "application/json; charset=utf-8",
};

export interface StaticWebServer {
  baseUrl: string;
  stop: () => Promise<void>;
}

/**
 * Lightweight static server serving the production `web/dist` bundle for
 * `page.routeWebSocket()` contract tests without spawning `sgs-server`.
 */
export async function startStaticWebServer(): Promise<StaticWebServer> {
  if (!fs.existsSync(path.join(webDistDir, "index.html"))) {
    throw new Error(
      `web/dist/index.html not found at ${webDistDir}; run 'npm run build' in web/ first`,
    );
  }

  const server = http.createServer((req, res) => {
    const reqUrl = (req.url ?? "/").split("?")[0];
    if (reqUrl === "/api/health") {
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(
        JSON.stringify({
          status: "ok",
          version: "0.1.0-mock",
          protocol_version: 1,
        }),
      );
      return;
    }

    const relPath = reqUrl === "/" ? "index.html" : reqUrl.replace(/^\/+/, "");
    const candidate = path.resolve(webDistDir, relPath);
    const filePath =
      candidate.startsWith(webDistDir) &&
      fs.existsSync(candidate) &&
      fs.statSync(candidate).isFile()
        ? candidate
        : path.join(webDistDir, "index.html");

    const ext = path.extname(filePath);
    res.writeHead(200, {
      "Content-Type": MIME_TYPES[ext] ?? "application/octet-stream",
    });
    fs.createReadStream(filePath).pipe(res);
  });

  await new Promise<void>((resolve) => {
    server.listen(0, "127.0.0.1", () => resolve());
  });

  const addr = server.address();
  if (!addr || typeof addr === "string") {
    throw new Error("Failed to bind static test server");
  }

  return {
    baseUrl: `http://127.0.0.1:${addr.port}`,
    stop: async () => {
      await new Promise<void>((resolve) => server.close(() => resolve()));
    },
  };
}

export interface SubmitActionRecord {
  prompt_id: number;
  action: Action;
}

export interface MockTableHarness {
  sentMessages: ClientMessage[];
  submittedActions: SubmitActionRecord[];
  send: (msg: ServerMessage) => void;
  pushFrame: (
    view: PlayerView,
    options?: {
      matchId?: string;
      events?: ViewEvent[];
      drafting?: DraftingPublicState | null;
      phase?: RoomPublicState["phase"];
    },
  ) => void;
  waitForSubmitAction: (
    predicate?: (rec: SubmitActionRecord) => boolean,
    timeoutMs?: number,
  ) => Promise<SubmitActionRecord>;
  clearSubmittedActions: () => void;
}

export function makeRoomSnapshot(
  phase: RoomPublicState["phase"] = "Playing",
  viewerSeat: Seat = 0,
): RoomPublicState {
  return {
    room_id: "room-contract-test",
    phase,
    host_member_id: "m-self",
    max_humans: 8,
    settings: {
      ai_preset: "Standard",
      ai_max_think_ms: 500,
      ai_min_step_delay_ms: 0,
      human_turn_timeout_secs: null,
    },
    members: [
      {
        member_id: "m-self",
        nickname: "测试主公",
        online: true,
        is_host: true,
        seat: viewerSeat,
        ai_takeover: false,
      },
    ],
  };
}

export function makeCard(
  id: CardId,
  kind: CardKind,
  suit: Suit = "Spade",
  rank = 7,
): CardView {
  return {
    id,
    kind,
    suit,
    rank,
    color: suit === "Heart" || suit === "Diamond" ? "Red" : "Black",
  };
}

export function makeSeat(
  seat: Seat,
  overrides: Partial<SeatPublicView> = {},
): SeatPublicView {
  const defaultGenerals = [0, 8, 9, 13, 17, 18, 21, 28];
  const defaultKingdoms = [
    "Wei",
    "Shu",
    "Shu",
    "Shu",
    "Wu",
    "Wu",
    "Wu",
    "Qun",
  ] as const;
  const defaultGenders = [
    "Male",
    "Male",
    "Male",
    "Male",
    "Male",
    "Male",
    "Female",
    "Female",
  ] as const;

  return {
    seat,
    general: defaultGenerals[seat] ?? 0,
    kingdom: defaultKingdoms[seat] ?? "Wei",
    gender: defaultGenders[seat] ?? "Male",
    hp: seat === 0 ? 5 : 4,
    max_hp: seat === 0 ? 5 : 4,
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
    max_hand_size: seat === 0 ? 5 : 4,
    role: seat === 0 ? "Lord" : null,
    distance_from_me: seat === 0 ? null : Math.min(seat, 8 - seat),
    in_my_attack_range: seat === 1 || seat === 7,
    ...overrides,
  };
}

export function makeSkillHint(
  skillId: SkillId,
  overrides: Partial<UsableSkillHint> = {},
): UsableSkillHint {
  return {
    skill_id: skillId,
    source: "General",
    equip_slot: null,
    wire_kind: "UseActiveSkill",
    output_kind: null,
    eligible_cards: [],
    min_cards: 0,
    max_cards: 0,
    card_count_rule: "Fixed",
    same_suit: false,
    valid_targets: [],
    secondary_valid_targets: [],
    min_targets: 0,
    max_targets: 0,
    card_target_cap_override: null,
    ordered_targets: false,
    can_recast: false,
    range_bypass: "Never",
    range_bypass_targets: [],
    options: [],
    ...overrides,
  };
}

export function makePlayerView(
  overrides: Partial<PlayerView> = {},
  seatOverrides: Partial<Record<Seat, Partial<SeatPublicView>>> = {},
): PlayerView {
  const seats = [0, 1, 2, 3, 4, 5, 6, 7].map((s) =>
    makeSeat(s, seatOverrides[s]),
  ) as PlayerView["seats"];

  const viewerSeat = overrides.viewer_seat ?? 0;
  const myPrompt: Prompt | null = overrides.my_prompt ?? null;

  return {
    match_id: 1,
    frame_seq: 1,
    turn_count: 1,
    round: 1,
    status: "Playing",
    result: null,
    active_turn_seat: viewerSeat,
    active_phase: "Play",
    draw_pile_count: 108,
    discard_pile_count: 12,
    discard_pile_top: [makeCard(150, "Slash", "Spade", 9)],
    processing_zone: [],
    active_decision: myPrompt
      ? {
          seat: myPrompt.seat,
          prompt_id: myPrompt.id,
          prompt_label: myPrompt.kind.type,
        }
      : {
          seat: viewerSeat,
          prompt_id: 1,
          prompt_label: "PlayPhase",
        },
    seats,
    viewer_seat: viewerSeat,
    my_role: viewerSeat === 0 ? "Lord" : "Rebel",
    my_hand: [],
    my_prompt: myPrompt,
    ...overrides,
  };
}

/**
 * Mounts a `page.routeWebSocket()` interceptor and opens the app directly into
 * the mocked session (bypassing manual JoinRoom typing so every contract test
 * stays focused and fast).
 */
export async function openMockTable(
  page: Page,
  baseUrl: string,
  initial: {
    phase?: RoomPublicState["phase"];
    room?: RoomPublicState;
    view: PlayerView;
    events?: ViewEvent[];
    drafting?: DraftingPublicState | null;
  },
): Promise<MockTableHarness> {
  const sentMessages: ClientMessage[] = [];
  const submittedActions: SubmitActionRecord[] = [];
  let activeWs: WebSocketRoute | null = null;
  let waitResolve: (() => void) | null = null;
  let wsConnectedResolve: (() => void) | null = null;
  const wsConnected = new Promise<void>((resolve) => {
    wsConnectedResolve = resolve;
  });

  await page.routeWebSocket("**/ws", (ws) => {
    activeWs = ws;
    ws.onMessage((raw) => {
      if (typeof raw !== "string") return;
      const msg = JSON.parse(raw) as ClientMessage;
      sentMessages.push(msg);
      if (msg.type === "SubmitAction") {
        submittedActions.push({
          prompt_id: msg.prompt_id,
          action: msg.action,
        });
        if (waitResolve) {
          const r = waitResolve;
          waitResolve = null;
          r();
        }
      }
    });

    const viewerSeat = initial.view.viewer_seat ?? 0;
    const phase = initial.phase ?? "Playing";

    const sendInit = (m: ServerMessage) => ws.send(JSON.stringify(m));
    sendInit({
      type: "Welcome",
      protocol_version: 1,
      server_version: "0.1.0-mock",
      is_loopback: true,
    });
    sendInit({
      type: "SessionAssigned",
      room_id: "room-contract-test",
      member_id: "m-self",
      nickname: "测试主公",
      session_token: "mock-token-contract",
      reconnected: false,
    });
    sendInit({
      type: "RoomSnapshot",
      room: initial.room ?? makeRoomSnapshot(phase, viewerSeat),
    });
    sendInit({
      type: "GameFrame",
      match_id: "match-contract-1",
      view: initial.view,
      events: initial.events ?? [],
      drafting: initial.drafting ?? null,
    });

    if (wsConnectedResolve) {
      const r = wsConnectedResolve;
      wsConnectedResolve = null;
      r();
    }
  });

  await page.goto(baseUrl);
  await wsConnected;

  const send = (msg: ServerMessage) => {
    if (!activeWs) {
      throw new Error("Mock WebSocket is not connected");
    }
    activeWs.send(JSON.stringify(msg));
  };

  const pushFrame: MockTableHarness["pushFrame"] = (view, opts = {}) => {
    if (opts.phase) {
      send({
        type: "RoomSnapshot",
        room: makeRoomSnapshot(opts.phase, view.viewer_seat ?? 0),
      });
    }
    send({
      type: "GameFrame",
      match_id: opts.matchId ?? "match-contract-1",
      view,
      events: opts.events ?? [],
      drafting: opts.drafting ?? null,
    });
  };

  const waitForSubmitAction: MockTableHarness["waitForSubmitAction"] = async (
    predicate,
    timeoutMs = 5_000,
  ) => {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      const found = predicate
        ? submittedActions.find(predicate)
        : submittedActions[submittedActions.length - 1];
      if (found) {
        return found;
      }
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, 100);
        waitResolve = () => {
          clearTimeout(timer);
          resolve();
        };
      });
    }
    throw new Error(
      `Timed out waiting for SubmitAction. Recorded actions: ${JSON.stringify(submittedActions)}`,
    );
  };

  return {
    sentMessages,
    submittedActions,
    send,
    pushFrame,
    waitForSubmitAction,
    clearSubmittedActions: () => {
      submittedActions.length = 0;
    },
  };
}
