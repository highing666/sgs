import type {
  Action,
  CardId,
  CardKind,
  CardView,
  EquipSlot,
  PlayerView,
  PromptKind,
  Seat,
  SkillId,
  SkillSource,
} from "../generated/protocol";
import { getGeneralInfo } from "../i18n/generals";

export interface SkillOptionSpec {
  value: number;
  label: string;
}

export interface PlaySkillUiSpec {
  skillId: SkillId;
  /** `"UseCard"` emits `Action::UseCard`; `"UseActiveSkill"` emits `Action::UseActiveSkill`. */
  wireKind: "UseCard" | "UseActiveSkill";
  /** Required for `UseCard` virtual conversions. */
  asCard?: CardKind;
  allowRecast?: boolean;
  allowEquipCards: boolean;
  /** `null` means dynamic (e.g. Zhiheng/Rende >= 1, or Dimeng = |handA - handB|). */
  minCards: number;
  maxCards: number;
  minTargets: number;
  maxTargets: number;
  orderedTargets?: boolean;
  options?: readonly SkillOptionSpec[];
  instruction: string;
}

export interface RespondConversionCandidate {
  skillId: SkillId;
  source: SkillSource;
  equipSlot: EquipSlot | null;
  outputKind: CardKind;
  cardCount: number;
  allowEquipCards: boolean;
  instruction: string;
}

const SLASH_KINDS: readonly CardKind[] = ["Slash", "FireSlash", "ThunderSlash"];

export function isSlashKind(kind: CardKind): boolean {
  return SLASH_KINDS.includes(kind);
}

export function getViewerEquipCards(
  view: PlayerView,
  viewerSeat: Seat,
): CardView[] {
  const sv = view.seats[viewerSeat];
  if (!sv) return [];
  const out: CardView[] = [];
  if (sv.equips.weapon) out.push(sv.equips.weapon);
  if (sv.equips.armor) out.push(sv.equips.armor);
  if (sv.equips.offensive_horse) out.push(sv.equips.offensive_horse);
  if (sv.equips.defensive_horse) out.push(sv.equips.defensive_horse);
  return out;
}

export function findViewerCard(
  view: PlayerView,
  viewerSeat: Seat,
  cardId: CardId,
): { card: CardView; inHand: boolean } | null {
  const handCard = view.my_hand.find((c) => c.id === cardId);
  if (handCard) return { card: handCard, inHand: true };
  const eqCard = getViewerEquipCards(view, viewerSeat).find(
    (c) => c.id === cardId,
  );
  if (eqCard) return { card: eqCard, inHand: false };
  return null;
}

const PLAY_SKILL_SPECS: Partial<Record<SkillId, PlaySkillUiSpec>> = {
  // ---- Virtual Card Conversions (emit Action::UseCard) ----
  Spear: {
    skillId: "Spear",
    wireKind: "UseCard",
    asCard: "Slash",
    allowEquipCards: false,
    minCards: 2,
    maxCards: 2,
    minTargets: 1,
    maxTargets: 2,
    instruction: "丈八蛇矛：请选择 2 张手牌并指定【杀】目标",
  },
  Wusheng: {
    skillId: "Wusheng",
    wireKind: "UseCard",
    asCard: "Slash",
    allowEquipCards: true,
    minCards: 1,
    maxCards: 1,
    minTargets: 1,
    maxTargets: 3,
    instruction: "武圣：请选择 1 张红色手牌或装备牌并指定【杀】目标",
  },
  Longdan: {
    skillId: "Longdan",
    wireKind: "UseCard",
    asCard: "Slash",
    allowEquipCards: false,
    minCards: 1,
    maxCards: 1,
    minTargets: 1,
    maxTargets: 3,
    instruction: "龙胆：请选择 1 张【闪】并指定【杀】目标",
  },
  Huoji: {
    skillId: "Huoji",
    wireKind: "UseCard",
    asCard: "FireAttack",
    allowEquipCards: false,
    minCards: 1,
    maxCards: 1,
    minTargets: 1,
    maxTargets: 1,
    instruction: "火计：请选择 1 张红色手牌并指定 1 名有手牌的目标",
  },
  Lianhuan: {
    skillId: "Lianhuan",
    wireKind: "UseCard",
    asCard: "IronChain",
    allowRecast: true,
    allowEquipCards: false,
    minCards: 1,
    maxCards: 1,
    minTargets: 1,
    maxTargets: 2,
    instruction: "连环：请选择 1 张梅花手牌，指定 1~2 名目标或直接重铸",
  },
  Qixi: {
    skillId: "Qixi",
    wireKind: "UseCard",
    asCard: "Dismantlement",
    allowEquipCards: true,
    minCards: 1,
    maxCards: 1,
    minTargets: 1,
    maxTargets: 1,
    instruction: "奇袭：请选择 1 张黑色手牌或装备牌并指定 1 名目标",
  },
  Luanji: {
    skillId: "Luanji",
    wireKind: "UseCard",
    asCard: "ArcheryAttack",
    allowEquipCards: false,
    minCards: 2,
    maxCards: 2,
    minTargets: 0,
    maxTargets: 0,
    instruction: "乱击：请选择 2 张同花色手牌视为使用【万箭齐发】",
  },

  // ---- Active Skills (emit Action::UseActiveSkill) ----
  Quhu: {
    skillId: "Quhu",
    wireKind: "UseActiveSkill",
    allowEquipCards: false,
    minCards: 0,
    maxCards: 0,
    minTargets: 1,
    maxTargets: 1,
    instruction: "驱虎：请指定 1 名体力大于你且有手牌的角色拼点",
  },
  Rende: {
    skillId: "Rende",
    wireKind: "UseActiveSkill",
    allowEquipCards: false,
    minCards: 1,
    maxCards: 99,
    minTargets: 1,
    maxTargets: 1,
    instruction: "仁德：请选择至少 1 张手牌并指定 1 名其他角色交给对方",
  },
  Jijiang: {
    skillId: "Jijiang",
    wireKind: "UseActiveSkill",
    allowEquipCards: false,
    minCards: 0,
    maxCards: 0,
    minTargets: 1,
    maxTargets: 3,
    instruction: "激将：请指定攻击范围内的【杀】目标（由其他蜀势力角色响应）",
  },
  Yijue: {
    skillId: "Yijue",
    wireKind: "UseActiveSkill",
    allowEquipCards: true,
    minCards: 1,
    maxCards: 1,
    minTargets: 1,
    maxTargets: 1,
    instruction: "义绝：请弃置 1 张牌并指定 1 名有手牌的其他角色",
  },
  Zhiheng: {
    skillId: "Zhiheng",
    wireKind: "UseActiveSkill",
    allowEquipCards: true,
    minCards: 1,
    maxCards: 99,
    minTargets: 0,
    maxTargets: 0,
    instruction: "制衡：请选择任意张手牌或装备牌弃置并摸等量牌",
  },
  Kurou: {
    skillId: "Kurou",
    wireKind: "UseActiveSkill",
    allowEquipCards: true,
    minCards: 1,
    maxCards: 1,
    minTargets: 0,
    maxTargets: 0,
    instruction: "苦肉：请选择 1 张手牌或装备牌弃置并失去 1 点体力",
  },
  Fanjian: {
    skillId: "Fanjian",
    wireKind: "UseActiveSkill",
    allowEquipCards: false,
    minCards: 1,
    maxCards: 1,
    minTargets: 1,
    maxTargets: 1,
    instruction: "反间：请选择 1 张手牌并指定 1 名其他角色",
  },
  Guose: {
    skillId: "Guose",
    wireKind: "UseActiveSkill",
    allowEquipCards: true,
    minCards: 1,
    maxCards: 1,
    minTargets: 1,
    maxTargets: 1,
    options: [
      { value: 0, label: "贴【乐不思蜀】" },
      { value: 1, label: "弃场上【乐不思蜀】" },
    ],
    instruction: "国色：请选择模式，再选 1 张方块牌并指定目标",
  },
  Jieyin: {
    skillId: "Jieyin",
    wireKind: "UseActiveSkill",
    allowEquipCards: false,
    minCards: 2,
    maxCards: 2,
    minTargets: 1,
    maxTargets: 1,
    instruction: "结姻：请选择 2 张手牌并指定 1 名已受伤男性角色",
  },
  Dimeng: {
    skillId: "Dimeng",
    wireKind: "UseActiveSkill",
    allowEquipCards: true,
    minCards: 0,
    maxCards: 99,
    minTargets: 2,
    maxTargets: 2,
    instruction: "缔盟：请先选 2 名其他角色，再弃置两者手牌差张数的牌",
  },
  Tianyi: {
    skillId: "Tianyi",
    wireKind: "UseActiveSkill",
    allowEquipCards: false,
    minCards: 0,
    maxCards: 0,
    minTargets: 1,
    maxTargets: 1,
    instruction: "天义：请指定 1 名有手牌的其他角色拼点",
  },
  Qingnang: {
    skillId: "Qingnang",
    wireKind: "UseActiveSkill",
    allowEquipCards: false,
    minCards: 1,
    maxCards: 1,
    minTargets: 1,
    maxTargets: 1,
    instruction: "青囊：请选择 1 张手牌并指定 1 名已受伤角色回复 1 点体力",
  },
  Lijian: {
    skillId: "Lijian",
    wireKind: "UseActiveSkill",
    allowEquipCards: true,
    minCards: 1,
    maxCards: 1,
    minTargets: 2,
    maxTargets: 2,
    orderedTargets: true,
    instruction: "离间：请选择 1 张牌，并依次指定 2 名男性角色（目标1 先打出【杀】）",
  },
  Huangtian: {
    skillId: "Huangtian",
    wireKind: "UseActiveSkill",
    allowEquipCards: false,
    minCards: 1,
    maxCards: 1,
    minTargets: 0,
    maxTargets: 1,
    instruction: "黄天：请选择 1 张手牌【闪】或【闪电】交给主公张角",
  },
  Luanwu: {
    skillId: "Luanwu",
    wireKind: "UseActiveSkill",
    allowEquipCards: false,
    minCards: 0,
    maxCards: 0,
    minTargets: 0,
    maxTargets: 0,
    instruction: "乱武（限定技）：点击确认立即发动，令所有其他角色使用【杀】或失去体力",
  },
};

export function getPlaySkillSpec(skillId: SkillId): PlaySkillUiSpec | null {
  return PLAY_SKILL_SPECS[skillId] ?? null;
}

export function getDimengRequiredCardCount(
  view: PlayerView,
  selectedTargets: readonly Seat[],
): number | null {
  if (selectedTargets.length !== 2) return null;
  const a = view.seats[selectedTargets[0]];
  const b = view.seats[selectedTargets[1]];
  if (!a || !b) return null;
  return Math.abs(a.hand_count - b.hand_count);
}

export function isCardEligibleForPlaySkill(
  skillId: SkillId,
  card: CardView,
  inHand: boolean,
  view: PlayerView,
  viewerSeat: Seat,
  selectedCardIds: readonly CardId[],
): boolean {
  const spec = getPlaySkillSpec(skillId);
  if (!spec || spec.maxCards === 0) return false;
  if (!inHand && !spec.allowEquipCards) return false;

  switch (skillId) {
    case "Wusheng":
    case "Huoji":
      return card.color === "Red";
    case "Qixi":
      return card.color === "Black";
    case "Lianhuan":
      return card.suit === "Club";
    case "Guose":
      return card.suit === "Diamond";
    case "Longdan":
      return card.kind === "Jink";
    case "Huangtian":
      return card.kind === "Jink" || card.kind === "Lightning";
    case "Luanji": {
      if (selectedCardIds.length === 0 || selectedCardIds.includes(card.id)) {
        return true;
      }
      const first = findViewerCard(view, viewerSeat, selectedCardIds[0]);
      return first !== null && first.card.suit === card.suit;
    }
    default:
      return true;
  }
}

/**
 * Mirrors `sgs-core`'s `slash_ignores_distance` rules (`engine/skills/passive.rs`):
 * - `Wusheng` Diamond Slash
 * - `Tianyi` (Taishici, non-sealed) Won allows out-of-range Slash targets
 * - `Zhaxiang` (JieHuanggai, Locked Skill) Red Slash ignores distance
 * - Also honors any out-of-range physical Slash target already present in `PlayableCardHint`.
 */
function canSlashBypassAttackRange(
  skillId: SkillId,
  view: PlayerView,
  viewerSeat: Seat,
  selectedCardIds: readonly CardId[],
): boolean {
  const selfSeat = view.seats[viewerSeat];
  if (!selfSeat) return false;

  const selectedCards = selectedCardIds
    .map((id) => findViewerCard(view, viewerSeat, id)?.card)
    .filter((c): c is CardView => c !== undefined);

  const genInfo = getGeneralInfo(selfSeat.general);
  const ownedSkills = new Set<SkillId>(genInfo?.skills ?? []);

  if (
    skillId === "Wusheng" &&
    selectedCards.length > 0 &&
    selectedCards[0].suit === "Diamond"
  ) {
    return true;
  }

  // Tianyi (Taishici): non-locked skill; while unsealed, winning Pindian removes Slash range limit.
  if (ownedSkills.has("Tianyi") && !selfSeat.skills_sealed) {
    return true;
  }

  // Zhaxiang (JieHuanggai): Locked Skill; Red Slash ignores distance (2 Red cards for Spear, 1 Red card otherwise).
  if (ownedSkills.has("Zhaxiang")) {
    if (
      selectedCards.length === 0 ||
      selectedCards.every((c) => c.color === "Red")
    ) {
      return true;
    }
  }

  // If the server already marked any out-of-range target legal for a physical Slash in hand,
  // allow selecting out-of-range targets for Slash conversions too.
  if (view.my_prompt?.kind.type === "PlayPhase") {
    for (const hint of view.my_prompt.kind.playable_cards) {
      const card = view.my_hand.find((c) => c.id === hint.card_id);
      if (
        card &&
        isSlashKind(card.kind) &&
        hint.valid_targets.some((t) => !view.seats[t]?.in_my_attack_range)
      ) {
        return true;
      }
    }
  }

  return false;
}

export function getEligibleTargetsForPlaySkill(
  skillId: SkillId,
  view: PlayerView,
  viewerSeat: Seat,
  selectedCardIds: readonly CardId[],
  option: number | null,
): Set<Seat> {
  const spec = getPlaySkillSpec(skillId);
  const out = new Set<Seat>();
  if (!spec || spec.maxTargets === 0) return out;

  const selfSeat = view.seats[viewerSeat];
  const aliveSeats = view.seats.filter((s) => s.alive);
  const otherAlive = aliveSeats.filter((s) => s.seat !== viewerSeat);

  switch (skillId) {
    case "Spear":
    case "Longdan":
    case "Jijiang":
    case "Wusheng": {
      const ignoreRange = canSlashBypassAttackRange(
        skillId,
        view,
        viewerSeat,
        selectedCardIds,
      );
      for (const s of otherAlive) {
        if (ignoreRange || s.in_my_attack_range) out.add(s.seat);
      }
      return out;
    }

    case "Huoji":
      for (const s of aliveSeats) {
        if (s.hand_count > 0) out.add(s.seat);
      }
      return out;

    case "Lianhuan":
      for (const s of aliveSeats) {
        out.add(s.seat);
      }
      return out;

    case "Qixi":
      for (const s of otherAlive) {
        const hasAnyCard =
          s.hand_count > 0 ||
          s.equips.weapon !== null ||
          s.equips.armor !== null ||
          s.equips.offensive_horse !== null ||
          s.equips.defensive_horse !== null ||
          s.judge_zone.length > 0;
        if (hasAnyCard) out.add(s.seat);
      }
      return out;

    case "Quhu":
      for (const s of otherAlive) {
        if (s.hp > selfSeat.hp && s.hand_count > 0) out.add(s.seat);
      }
      return out;

    case "Rende":
    case "Fanjian":
      for (const s of otherAlive) {
        out.add(s.seat);
      }
      return out;

    case "Yijue":
    case "Tianyi":
      for (const s of otherAlive) {
        if (s.hand_count > 0) out.add(s.seat);
      }
      return out;

    case "Guose": {
      const mode = option ?? 0;
      if (mode === 1) {
        for (const s of aliveSeats) {
          if (s.judge_zone.some((j) => j.virtual_as === "Indulgence")) {
            out.add(s.seat);
          }
        }
      } else {
        for (const s of otherAlive) {
          if (!s.judge_zone.some((j) => j.virtual_as === "Indulgence")) {
            out.add(s.seat);
          }
        }
      }
      return out;
    }

    case "Jieyin":
      for (const s of otherAlive) {
        if (s.gender === "Male" && s.hp < s.max_hp) out.add(s.seat);
      }
      return out;

    case "Dimeng":
      for (const s of otherAlive) {
        out.add(s.seat);
      }
      return out;

    case "Qingnang":
      for (const s of aliveSeats) {
        if (s.hp < s.max_hp) out.add(s.seat);
      }
      return out;

    case "Lijian":
      for (const s of otherAlive) {
        if (s.gender === "Male") out.add(s.seat);
      }
      return out;

    case "Huangtian":
      if (view.seats[0]?.alive && viewerSeat !== 0) {
        out.add(0);
      }
      return out;

    default:
      for (const s of otherAlive) {
        out.add(s.seat);
      }
      return out;
  }
}

export function canConfirmPlaySkill(
  skillId: SkillId,
  view: PlayerView,
  selectedCardIds: readonly CardId[],
  selectedTargets: readonly Seat[],
): boolean {
  const spec = getPlaySkillSpec(skillId);
  if (!spec) return false;

  if (skillId === "Dimeng") {
    const diff = getDimengRequiredCardCount(view, selectedTargets);
    if (diff === null) return false;
    const totalHands =
      (view.seats[selectedTargets[0]]?.hand_count ?? 0) +
      (view.seats[selectedTargets[1]]?.hand_count ?? 0);
    return totalHands > 0 && selectedCardIds.length === diff;
  }

  const cardsOk =
    selectedCardIds.length >= spec.minCards &&
    selectedCardIds.length <= spec.maxCards;
  const targetsOk =
    selectedTargets.length >= spec.minTargets &&
    selectedTargets.length <= spec.maxTargets;
  return cardsOk && targetsOk;
}

export function buildPlaySkillAction(
  skillId: SkillId,
  selectedCardIds: readonly CardId[],
  selectedTargets: readonly Seat[],
  option: number | null,
  recast = false,
): Action {
  const spec = getPlaySkillSpec(skillId);
  if (spec?.wireKind === "UseCard") {
    return {
      type: "UseCard",
      cards: [...selectedCardIds],
      targets: recast ? [] : [...selectedTargets],
      as_card: spec.asCard ?? null,
      recast,
      skill_id: skillId,
    };
  }
  return {
    type: "UseActiveSkill",
    skill_id: skillId,
    cards: [...selectedCardIds],
    targets: [...selectedTargets],
    option: spec?.options ? (option ?? 0) : null,
  };
}

/**
 * Compute all legal virtual-card conversion skills available to `viewerSeat`
 * during a `RespondCard` prompt (matching `VIRTUAL_CONVERSIONS` in `sgs-core`).
 */
export function getRespondConversionCandidates(
  view: PlayerView,
  viewerSeat: Seat,
  kind: Extract<PromptKind, { type: "RespondCard" }>,
): RespondConversionCandidate[] {
  if (kind.respond_kind === "Discard") return [];
  const sv = view.seats[viewerSeat];
  if (!sv || !sv.alive) return [];

  const out: RespondConversionCandidate[] = [];
  const isUse = kind.respond_kind === "Use";
  const req = kind.required_cards;
  const handCount = view.my_hand.length;
  const equipCards = getViewerEquipCards(view, viewerSeat);

  // 1. Equipment Weapon: Spear (2 Hand -> Slash)
  if (
    sv.equips.weapon?.kind === "Spear" &&
    req.includes("Slash") &&
    handCount >= 2
  ) {
    out.push({
      skillId: "Spear",
      source: "Equipment",
      equipSlot: "Weapon",
      outputKind: "Slash",
      cardCount: 2,
      allowEquipCards: false,
      instruction: "丈八蛇矛：请选择 2 张手牌视为【杀】",
    });
  }

  // General conversion skills are suppressed when skills_sealed is true.
  if (sv.skills_sealed) {
    return out;
  }

  const genInfo = getGeneralInfo(sv.general);
  const ownedSkills = new Set<SkillId>(genInfo?.skills ?? []);

  // 2. Wusheng (1 Red Hand/Equip -> Slash)
  if (ownedSkills.has("Wusheng") && req.includes("Slash")) {
    const hasRed =
      view.my_hand.some((c) => c.color === "Red") ||
      equipCards.some((c) => c.color === "Red");
    if (hasRed) {
      out.push({
        skillId: "Wusheng",
        source: "General",
        equipSlot: null,
        outputKind: "Slash",
        cardCount: 1,
        allowEquipCards: true,
        instruction: "武圣：请选择 1 张红色手牌或装备牌当【杀】",
      });
    }
  }

  // 3. Longdan (1 Hand Jink -> Slash OR 1 Hand Slash -> Jink)
  if (ownedSkills.has("Longdan")) {
    if (req.includes("Slash") && view.my_hand.some((c) => c.kind === "Jink")) {
      out.push({
        skillId: "Longdan",
        source: "General",
        equipSlot: null,
        outputKind: "Slash",
        cardCount: 1,
        allowEquipCards: false,
        instruction: "龙胆：请选择 1 张【闪】当【杀】",
      });
    } else if (
      req.includes("Jink") &&
      view.my_hand.some((c) => isSlashKind(c.kind))
    ) {
      out.push({
        skillId: "Longdan",
        source: "General",
        equipSlot: null,
        outputKind: "Jink",
        cardCount: 1,
        allowEquipCards: false,
        instruction: "龙胆：请选择 1 张【杀】当【闪】",
      });
    }
  }

  // 4. Qingguo (1 Black Hand -> Jink)
  if (
    ownedSkills.has("Qingguo") &&
    req.includes("Jink") &&
    view.my_hand.some((c) => c.color === "Black")
  ) {
    out.push({
      skillId: "Qingguo",
      source: "General",
      equipSlot: null,
      outputKind: "Jink",
      cardCount: 1,
      allowEquipCards: false,
      instruction: "倾国：请选择 1 张黑色手牌当【闪】",
    });
  }

  // 5. Kanpo (1 Black Hand -> Nullification, Use only)
  if (
    isUse &&
    ownedSkills.has("Kanpo") &&
    req.includes("Nullification") &&
    view.my_hand.some((c) => c.color === "Black")
  ) {
    out.push({
      skillId: "Kanpo",
      source: "General",
      equipSlot: null,
      outputKind: "Nullification",
      cardCount: 1,
      allowEquipCards: false,
      instruction: "看破：请选择 1 张黑色手牌当【无懈可击】使用",
    });
  }

  // 6. Jijiu (1 Red Hand/Equip -> Peach, Use only outside own turn)
  if (
    isUse &&
    view.active_turn_seat !== viewerSeat &&
    ownedSkills.has("Jijiu") &&
    req.includes("Peach")
  ) {
    const hasRed =
      view.my_hand.some((c) => c.color === "Red") ||
      equipCards.some((c) => c.color === "Red");
    if (hasRed) {
      out.push({
        skillId: "Jijiu",
        source: "General",
        equipSlot: null,
        outputKind: "Peach",
        cardCount: 1,
        allowEquipCards: true,
        instruction: "急救：请选择 1 张红色手牌或装备牌当【桃】使用",
      });
    }
  }

  return out;
}

export function isCardEligibleForRespondConversion(
  candidate: RespondConversionCandidate,
  card: CardView,
  inHand: boolean,
): boolean {
  if (!inHand && !candidate.allowEquipCards) return false;
  switch (candidate.skillId) {
    case "Spear":
      return inHand;
    case "Wusheng":
    case "Jijiu":
      return card.color === "Red";
    case "Qingguo":
    case "Kanpo":
      return card.color === "Black";
    case "Longdan":
      return candidate.outputKind === "Slash"
        ? card.kind === "Jink"
        : isSlashKind(card.kind);
    default:
      return false;
  }
}
