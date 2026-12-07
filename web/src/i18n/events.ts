import type { Seat, ViewEvent, Zone } from "../generated/protocol";
import {
  CARD_KIND_NAMES,
  DAMAGE_ELEMENT_NAMES,
  EQUIP_SLOT_NAMES,
  MATCH_RESULT_NAMES,
  PHASE_NAMES,
  ROLE_NAMES,
  SPECIAL_PILE_NAMES,
  SUIT_META,
  formatRank,
} from "./cards";
import { SKILL_DICT } from "./skills";

function describeZone(zone: Zone, seatLabel: (s: Seat) => string): string {
  if (zone === "DrawPile") return "摸牌堆";
  if (zone === "DiscardPile") return "弃牌堆";
  if (zone === "ProcessingZone") return "处理区";
  if ("Hand" in zone) return `${seatLabel(zone.Hand)}手牌区`;
  if ("EquipmentZone" in zone) {
    const [s, slot] = zone.EquipmentZone;
    return `${seatLabel(s)}${EQUIP_SLOT_NAMES[slot]}`;
  }
  if ("JudgeZone" in zone) return `${seatLabel(zone.JudgeZone)}判定区`;
  if ("SpecialPile" in zone) {
    const [s, kind] = zone.SpecialPile;
    return `${seatLabel(s)}${SPECIAL_PILE_NAMES[kind]}`;
  }
  const _exhaustive: never = zone;
  return String(_exhaustive);
}

/**
 * Exhaustive Chinese battle-log formatter for all 31 `ViewEvent` variants.
 * Returns `null` for noisy internal phase-end/cleanup/pass events to keep the log readable.
 */
export function formatViewEvent(
  event: ViewEvent,
  seatLabel: (seat: Seat) => string,
): string | null {
  switch (event.type) {
    case "GeneralsRevealed":
      return "全体武将明置，对局开始";
    case "RoundStarted":
      return `—— 第 ${event.round} 轮开始 ——`;
    case "TurnStarted":
      return `▶ ${seatLabel(event.seat)} 开始第 ${event.turn_count} 回合`;
    case "TurnSkippedByTurnedOver":
      return `${seatLabel(event.seat)} 翻回正面，跳过本回合`;
    case "TurnEnded":
      return `${seatLabel(event.seat)} 回合结束`;
    case "PhaseStarted":
      if (event.phase === "Play" || event.phase === "Discard" || event.phase === "Judge") {
        return `${seatLabel(event.seat)} 进入${PHASE_NAMES[event.phase]}`;
      }
      return null;
    case "PhaseSkipped":
      return `${seatLabel(event.seat)} 跳过${PHASE_NAMES[event.phase]}`;
    case "PhaseEnded":
      return null;
    case "CardsMoved": {
      if (event.reason === "Cleanup" || event.card_count === 0) {
        return null;
      }
      if (event.reason === "Draw" && typeof event.to === "object" && "Hand" in event.to) {
        return `${seatLabel(event.to.Hand)} 摸了 ${event.card_count} 张牌`;
      }
      if (event.reason === "Discard" && typeof event.from === "object" && "Hand" in event.from) {
        return `${seatLabel(event.from.Hand)} 弃置了 ${event.card_count} 张牌`;
      }
      if (event.reason === "Equip" && typeof event.to === "object" && "EquipmentZone" in event.to) {
        const [s, slot] = event.to.EquipmentZone;
        return `${seatLabel(s)} 装备了 ${EQUIP_SLOT_NAMES[slot]}`;
      }
      if (event.reason === "Obtain") {
        return `${describeZone(event.to, seatLabel)} 从 ${describeZone(event.from, seatLabel)} 获得 ${event.card_count} 张牌`;
      }
      if (event.reason === "DeathDiscard") {
        return `${describeZone(event.from, seatLabel)} 阵亡弃置 ${event.card_count} 张牌`;
      }
      return null;
    }
    case "CardMoveSkipped":
      return null;
    case "DeckReshuffled":
      return `牌堆重洗（共 ${event.card_count} 张）`;
    case "DrawSkippedEmptyDeck":
      return `${seatLabel(event.seat)} 摸牌堆不足（需求 ${event.requested}，实摸 ${event.actual}）`;
    case "SkillTriggered":
      return `${seatLabel(event.seat)} 发动【${SKILL_DICT[event.skill_id].name}】`;
    case "CardUsed": {
      const cardName = CARD_KIND_NAMES[event.kind];
      if (event.targets.length > 0) {
        const tgt = event.targets.map(seatLabel).join("、");
        return `${seatLabel(event.seat)} 对 ${tgt} 使用【${cardName}】`;
      }
      return `${seatLabel(event.seat)} 使用【${cardName}】`;
    }
    case "CardResponded":
      return `${seatLabel(event.seat)} 打出【${CARD_KIND_NAMES[event.kind]}】`;
    case "ResponsePassed":
      return null;
    case "CardRecast":
      return `${seatLabel(event.seat)} 重铸了【铁索连环】`;
    case "CardShown":
      return `${seatLabel(event.seat)} 展示 ${SUIT_META[event.suit].symbol}${formatRank(event.rank)}`;
    case "PindianResult":
      return `${seatLabel(event.initiator)} 与 ${seatLabel(event.target)} 拼点（${formatRank(event.initiator_rank)} vs ${formatRank(event.target_rank)}），${event.initiator_won ? "发起方胜" : "目标方胜"}`;
    case "NullifyResolved":
      return `【${CARD_KIND_NAMES[event.trick_kind]}】${event.was_nullified ? "被【无懈可击】抵消" : "生效"}（第 ${event.depth} 层）`;
    case "JudgeStarted":
      return `${seatLabel(event.seat)} 判定翻开 ${SUIT_META[event.suit].symbol}${formatRank(event.rank)}`;
    case "JudgeRetried":
      return `${seatLabel(event.retrier)} 为 ${seatLabel(event.judge_seat)} 改判为 ${SUIT_META[event.new_suit].symbol}${formatRank(event.new_rank)}`;
    case "JudgeResolved":
      return `${seatLabel(event.seat)} 判定生效：${SUIT_META[event.suit].symbol}${formatRank(event.rank)}`;
    case "DamageDealt": {
      const elem = event.element === "Normal" ? "" : DAMAGE_ELEMENT_NAMES[event.element];
      const src = event.source !== null ? `来自 ${seatLabel(event.source)} 的 ` : "";
      return `${seatLabel(event.target)} 受到${src}${event.amount} 点${elem}伤害`;
    }
    case "HpLost":
      return `${seatLabel(event.seat)} 失去 ${event.amount} 点体力`;
    case "HpRecovered":
      return `${seatLabel(event.seat)} 回复 ${event.amount} 点体力`;
    case "PlayerChainedChanged":
      return `${seatLabel(event.seat)} ${event.chained ? "进入横置状态" : "重置"}`;
    case "PlayerTurnedOverChanged":
      return `${seatLabel(event.seat)} ${event.turned_over ? "翻面（背面朝上）" : "翻回正面"}`;
    case "PlayerDied": {
      const by = event.killer !== null ? `（击杀者：${seatLabel(event.killer)}）` : "";
      return `☠ ${seatLabel(event.seat)}（${ROLE_NAMES[event.role]}）阵亡${by}`;
    }
    case "CascadeCleanupExecuted":
      return null;
    case "MatchFinished":
      return `★ 对局结束：${MATCH_RESULT_NAMES[event.result]}`;
    default: {
      const _exhaustive: never = event;
      return String(_exhaustive);
    }
  }
}
