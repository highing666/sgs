import type {
  Action,
  CardAssignment,
  CardId,
  CardView,
  DyingContext,
  EquipSlot,
  GeneralId,
  NullifyContext,
  PlayableCardHint,
  PlayerView,
  Prompt,
  PromptId,
  PromptKind,
  RespondKind,
  RespondSkillHint,
  Seat,
  SkillId,
  UsableSkillHint,
  ZoneCardPick,
} from "../generated/protocol";
import { CARD_KIND_NAMES } from "../i18n/cards";
import { getGeneralName } from "../i18n/generals";
import {
  CHOOSE_OPTION_REASON_NAMES,
  CHOOSE_ZONE_REASON_NAMES,
  RESPOND_KIND_META,
  RESPOND_REASON_NAMES,
  SELECT_CARDS_REASON_NAMES,
  SELECT_TARGETS_REASON_NAMES,
  formatPlaySkillInstruction,
  formatPlaySkillOptionLabel,
  formatRespondSkillInstruction,
} from "../i18n/prompts";
import { SKILL_DICT } from "../i18n/skills";

export interface EquipSlotSkillBinding {
  readonly slot: EquipSlot;
  readonly skillId: SkillId;
  readonly active: boolean;
}

export type GuanxingMoveDirection = "left" | "right" | "toTop" | "toBottom";

export interface PromptSessionState {
  readonly promptId: PromptId | null;
  readonly selectedCardIds: readonly CardId[];
  readonly selectedTargets: readonly Seat[];
  readonly activeSkillId: SkillId | null;
  readonly activeSkillOption: number | null;
  readonly guanxingTop: readonly CardId[];
  readonly guanxingBottom: readonly CardId[];
  readonly distributeAssignments: Readonly<Record<CardId, Seat>>;
  readonly actionError: string | null;
}

export interface PromptSubmission {
  readonly promptId: PromptId;
  readonly action: Action;
}

export interface PlaySkillOptionView {
  readonly option: number;
  readonly label: string;
  readonly selected: boolean;
}

export interface GuanxingViewModel {
  readonly top: readonly CardId[];
  readonly bottom: readonly CardId[];
  readonly cardsById: ReadonlyMap<CardId, CardView>;
}

export interface DistributeViewModel {
  readonly cards: readonly CardView[];
  readonly eligibleTargets: readonly Seat[];
  readonly assignmentsByCardId: Readonly<Record<CardId, Seat>>;
  readonly assignedCount: number;
  readonly minAssign: number;
  readonly maxAssign: number;
  readonly maxTargets: number;
  readonly targetsExceeded: boolean;
}

export interface DraftViewModel {
  readonly isLord: boolean;
  readonly candidates: readonly GeneralId[];
  readonly lordGeneral: GeneralId | null;
}

export interface PromptViewModel {
  readonly promptId: PromptId | null;
  readonly promptType: PromptKind["type"] | null;
  readonly viewerSeat: Seat;
  readonly selectableHandIds: ReadonlySet<CardId>;
  readonly selectableEquipIds: ReadonlySet<CardId>;
  readonly usableEquipSkills: readonly EquipSlotSkillBinding[];
  readonly targetableSeats: ReadonlySet<Seat>;
  readonly orderedTargets: readonly Seat[];
  readonly showOrderedTargetBadges: boolean;
  readonly selectedCardIds: readonly CardId[];
  readonly selectedTargets: readonly Seat[];
  readonly activeSkillId: SkillId | null;
  readonly activeSkillOption: number | null;
  readonly hasDraftSelection: boolean;
  readonly canConfirm: boolean;
  readonly canRecast: boolean;
  readonly canPass: boolean;
  readonly canEndPlayPhase: boolean;
  readonly banner: string;
  readonly confirmLabel: string;
  readonly generalPlaySkills: readonly UsableSkillHint[];
  readonly activePlaySkillOptions: readonly PlaySkillOptionView[];
  readonly generalRespondSkills: readonly RespondSkillHint[];
  readonly respondKind: RespondKind | null;
  readonly nullifyCtx: NullifyContext | null;
  readonly dyingCtx: DyingContext | null;
  readonly selectCardsCountLabel: string | null;
  readonly selectTargetsCountLabel: string | null;
  readonly externalSelectableCards: readonly CardView[];
  readonly guanxing: GuanxingViewModel | null;
  readonly distribute: DistributeViewModel | null;
  readonly draft: DraftViewModel | null;
  readonly actionError: string | null;
}

// ---------------------------------------------------------------------------
// Internal helpers for viewer cards & structured UsableSkillHint evaluation
// ---------------------------------------------------------------------------

function getViewerEquipCards(view: PlayerView, viewerSeat: Seat): CardView[] {
  const sv = view.seats[viewerSeat];
  if (!sv) return [];
  const out: CardView[] = [];
  if (sv.equips.weapon) out.push(sv.equips.weapon);
  if (sv.equips.armor) out.push(sv.equips.armor);
  if (sv.equips.offensive_horse) out.push(sv.equips.offensive_horse);
  if (sv.equips.defensive_horse) out.push(sv.equips.defensive_horse);
  return out;
}

function findViewerCard(
  view: PlayerView,
  viewerSeat: Seat,
  cardId: CardId,
): CardView | null {
  const handCard = view.my_hand.find((c) => c.id === cardId);
  if (handCard) return handCard;
  const eqCard = getViewerEquipCards(view, viewerSeat).find(
    (c) => c.id === cardId,
  );
  return eqCard ?? null;
}

interface ResolvedSkillMode {
  eligibleCards: readonly CardId[];
  baseValidTargets: readonly Seat[];
  resolvedOption: number | null;
}

function resolveSkillMode(
  hint: UsableSkillHint,
  option: number | null,
): ResolvedSkillMode {
  if (hint.options.length > 0) {
    const matched =
      (option !== null
        ? hint.options.find((o) => o.option === option)
        : undefined) ?? hint.options[0];
    return {
      eligibleCards: matched.eligible_cards,
      baseValidTargets: matched.valid_targets,
      resolvedOption: matched.option,
    };
  }
  return {
    eligibleCards: hint.eligible_cards,
    baseValidTargets: hint.valid_targets,
    resolvedOption: null,
  };
}

function getRequiredCardCount(
  hint: UsableSkillHint,
  view: PlayerView,
  selectedTargets: readonly Seat[],
): { min: number; max: number } | null {
  if (hint.card_count_rule === "TargetHandDiff") {
    if (selectedTargets.length !== 2) return null;
    const a = view.seats[selectedTargets[0]];
    const b = view.seats[selectedTargets[1]];
    if (!a || !b) return null;
    if (a.hand_count + b.hand_count === 0) return null;
    const diff = Math.abs(a.hand_count - b.hand_count);
    return { min: diff, max: diff };
  }
  return { min: hint.min_cards, max: hint.max_cards };
}

function getEffectiveMaxTargets(
  hint: UsableSkillHint,
  selectedCardIds: readonly CardId[],
): number {
  if (
    hint.card_target_cap_override !== null &&
    selectedCardIds.includes(hint.card_target_cap_override.card_id)
  ) {
    return hint.card_target_cap_override.max_targets;
  }
  return hint.max_targets;
}

function isRangeBypassSatisfied(
  hint: UsableSkillHint,
  view: PlayerView,
  viewerSeat: Seat,
  selectedCardIds: readonly CardId[],
): boolean {
  switch (hint.range_bypass) {
    case "Never":
      return false;
    case "Always":
      return true;
    case "AllCardsRed": {
      if (selectedCardIds.length === 0) return false;
      const cards = selectedCardIds
        .map((id) => findViewerCard(view, viewerSeat, id))
        .filter((c): c is CardView => c !== null);
      return (
        cards.length === selectedCardIds.length &&
        cards.every((c) => c.color === "Red")
      );
    }
    case "AnyCardDiamond": {
      return selectedCardIds.some(
        (id) => findViewerCard(view, viewerSeat, id)?.suit === "Diamond",
      );
    }
  }
}

function getEligibleTargetsForSkillHint(
  hint: UsableSkillHint,
  view: PlayerView,
  viewerSeat: Seat,
  selectedCardIds: readonly CardId[],
  selectedTargets: readonly Seat[],
  option: number | null,
): Set<Seat> {
  const out = new Set<Seat>();
  if (getEffectiveMaxTargets(hint, selectedCardIds) === 0) {
    return out;
  }
  const { eligibleCards, baseValidTargets } = resolveSkillMode(hint, option);

  // Asymmetric ordered 2-slot targets (e.g. Lijian [t1_defender, t2_duel_user])
  if (hint.ordered_targets && hint.secondary_valid_targets.length > 0) {
    if (selectedTargets.length === 0) {
      for (const s of baseValidTargets) out.add(s);
      return out;
    }
    out.add(selectedTargets[0]);
    for (const s of hint.secondary_valid_targets) {
      if (s !== selectedTargets[0]) out.add(s);
    }
    return out;
  }

  // Dynamic TargetHandDiff pair constraint (e.g. Dimeng)
  if (hint.card_count_rule === "TargetHandDiff") {
    if (selectedTargets.length === 1) {
      const first = selectedTargets[0];
      const h1 = view.seats[first]?.hand_count ?? 0;
      const budget = eligibleCards.length;
      out.add(first);
      for (const s of baseValidTargets) {
        if (s === first) continue;
        const h2 = view.seats[s]?.hand_count ?? 0;
        if (h1 + h2 > 0 && Math.abs(h1 - h2) <= budget) {
          out.add(s);
        }
      }
      return out;
    }
    for (const s of baseValidTargets) out.add(s);
    return out;
  }

  for (const s of baseValidTargets) out.add(s);
  if (isRangeBypassSatisfied(hint, view, viewerSeat, selectedCardIds)) {
    for (const s of hint.range_bypass_targets) out.add(s);
  }
  return out;
}

function isCardSelectableForSkillHint(
  hint: UsableSkillHint,
  card: CardView,
  view: PlayerView,
  viewerSeat: Seat,
  selectedCardIds: readonly CardId[],
  selectedTargets: readonly Seat[],
  option: number | null,
): boolean {
  const req = getRequiredCardCount(hint, view, selectedTargets);
  if (req !== null && req.max === 0 && !selectedCardIds.includes(card.id)) {
    return false;
  }
  const { eligibleCards } = resolveSkillMode(hint, option);
  if (!eligibleCards.includes(card.id)) {
    return false;
  }
  if (
    hint.same_suit &&
    selectedCardIds.length > 0 &&
    !selectedCardIds.includes(card.id)
  ) {
    const first = findViewerCard(view, viewerSeat, selectedCardIds[0]);
    return first !== null && first.suit === card.suit;
  }
  return true;
}

function getCardSelectionMaxForSkillHint(
  hint: UsableSkillHint,
  view: PlayerView,
  selectedTargets: readonly Seat[],
): number {
  const req = getRequiredCardCount(hint, view, selectedTargets);
  return req !== null ? req.max : hint.max_cards;
}

function canConfirmSkillHint(
  hint: UsableSkillHint,
  view: PlayerView,
  viewerSeat: Seat,
  selectedCardIds: readonly CardId[],
  selectedTargets: readonly Seat[],
  option: number | null,
): boolean {
  const { eligibleCards, baseValidTargets } = resolveSkillMode(hint, option);

  for (const id of selectedCardIds) {
    if (!eligibleCards.includes(id)) return false;
  }
  if (hint.same_suit && selectedCardIds.length >= 2) {
    const first = findViewerCard(view, viewerSeat, selectedCardIds[0]);
    if (!first) return false;
    for (let i = 1; i < selectedCardIds.length; i++) {
      const cur = findViewerCard(view, viewerSeat, selectedCardIds[i]);
      if (!cur || cur.suit !== first.suit) return false;
    }
  }
  const req = getRequiredCardCount(hint, view, selectedTargets);
  if (req === null) return false;
  if (selectedCardIds.length < req.min || selectedCardIds.length > req.max) {
    return false;
  }
  if (
    hint.card_count_rule === "TargetHandDiff" &&
    req.min > eligibleCards.length
  ) {
    return false;
  }

  const maxTargets = getEffectiveMaxTargets(hint, selectedCardIds);
  if (
    selectedTargets.length < hint.min_targets ||
    selectedTargets.length > maxTargets
  ) {
    return false;
  }
  if (hint.ordered_targets && hint.secondary_valid_targets.length > 0) {
    if (
      selectedTargets.length >= 1 &&
      !baseValidTargets.includes(selectedTargets[0])
    ) {
      return false;
    }
    if (
      selectedTargets.length >= 2 &&
      (!hint.secondary_valid_targets.includes(selectedTargets[1]) ||
        selectedTargets[1] === selectedTargets[0])
    ) {
      return false;
    }
    return true;
  }

  const allowed = new Set<Seat>(baseValidTargets);
  if (isRangeBypassSatisfied(hint, view, viewerSeat, selectedCardIds)) {
    for (const s of hint.range_bypass_targets) allowed.add(s);
  }
  return selectedTargets.every((s) => allowed.has(s));
}

function canRecastSkillHint(
  hint: UsableSkillHint,
  selectedCardIds: readonly CardId[],
  option: number | null,
): boolean {
  if (!hint.can_recast) return false;
  const { eligibleCards } = resolveSkillMode(hint, option);
  return (
    selectedCardIds.length >= hint.min_cards &&
    selectedCardIds.length <= hint.max_cards &&
    selectedCardIds.every((id) => eligibleCards.includes(id))
  );
}

function buildActionForSkillHint(
  hint: UsableSkillHint,
  selectedCardIds: readonly CardId[],
  selectedTargets: readonly Seat[],
  option: number | null,
  recast = false,
): Action {
  if (hint.wire_kind === "UseCard") {
    return {
      type: "UseCard",
      cards: [...selectedCardIds],
      targets: recast ? [] : [...selectedTargets],
      as_card: hint.output_kind,
      recast,
      skill_id: hint.skill_id,
    };
  }
  return {
    type: "UseActiveSkill",
    skill_id: hint.skill_id,
    cards: [...selectedCardIds],
    targets: [...selectedTargets],
    option:
      hint.options.length > 0
        ? resolveSkillMode(hint, option).resolvedOption
        : null,
  };
}

function pruneTargetsForSkillHint(
  hint: UsableSkillHint,
  view: PlayerView,
  viewerSeat: Seat,
  nextCards: readonly CardId[],
  prevTargets: readonly Seat[],
  option: number | null,
): Seat[] {
  const maxTargets = getEffectiveMaxTargets(hint, nextCards);
  if (maxTargets === 0 || prevTargets.length === 0) return [];
  const { baseValidTargets } = resolveSkillMode(hint, option);
  if (hint.ordered_targets && hint.secondary_valid_targets.length > 0) {
    return prevTargets.slice(0, maxTargets);
  }
  const allowed = new Set<Seat>(baseValidTargets);
  if (isRangeBypassSatisfied(hint, view, viewerSeat, nextCards)) {
    for (const s of hint.range_bypass_targets) allowed.add(s);
  }
  return prevTargets.filter((t) => allowed.has(t)).slice(0, maxTargets);
}

// ---------------------------------------------------------------------------
// State lifecycle
// ---------------------------------------------------------------------------

export function createPromptSessionState(
  prompt: Prompt | null = null,
): PromptSessionState {
  if (prompt?.kind.type === "GuanxingArrange") {
    return {
      promptId: prompt.id,
      selectedCardIds: [],
      selectedTargets: [],
      activeSkillId: null,
      activeSkillOption: null,
      guanxingTop: prompt.kind.cards.map((c) => c.id),
      guanxingBottom: [],
      distributeAssignments: {},
      actionError: null,
    };
  }
  return {
    promptId: prompt?.id ?? null,
    selectedCardIds: [],
    selectedTargets: [],
    activeSkillId: null,
    activeSkillOption: null,
    guanxingTop: [],
    guanxingBottom: [],
    distributeAssignments: {},
    actionError: null,
  };
}

export function syncPromptSession(
  state: PromptSessionState,
  prompt: Prompt | null,
  forceReset = false,
): PromptSessionState {
  const nextPromptId = prompt?.id ?? null;
  if (forceReset || nextPromptId !== state.promptId) {
    return createPromptSessionState(prompt);
  }
  return state;
}

export function applyActionRejected(
  state: PromptSessionState,
  promptId: PromptId | null,
  reason: string,
): PromptSessionState {
  if (
    promptId !== null &&
    state.promptId !== null &&
    state.promptId !== promptId
  ) {
    return state;
  }
  return {
    ...state,
    actionError: reason,
  };
}

export function clearActionError(
  state: PromptSessionState,
): PromptSessionState {
  if (state.actionError === null) {
    return state;
  }
  return {
    ...state,
    actionError: null,
  };
}

export function clearPromptDraft(
  state: PromptSessionState,
  prompt: Prompt | null,
): PromptSessionState {
  const fresh = createPromptSessionState(prompt);
  return {
    ...fresh,
    promptId: prompt?.id ?? state.promptId,
    actionError: state.actionError,
  };
}

function getActivePlaySkillHint(
  prompt: Prompt | null,
  state: PromptSessionState,
): UsableSkillHint | null {
  if (prompt?.kind.type !== "PlayPhase" || state.activeSkillId === null) {
    return null;
  }
  return (
    prompt.kind.usable_skills.find((s) => s.skill_id === state.activeSkillId) ??
    null
  );
}

function getActiveRespondConversion(
  prompt: Prompt | null,
  state: PromptSessionState,
): RespondSkillHint | null {
  if (prompt?.kind.type !== "RespondCard" || state.activeSkillId === null) {
    return null;
  }
  return (
    prompt.kind.usable_skills.find((c) => c.skill_id === state.activeSkillId) ??
    null
  );
}

function formatCountRange(min: number, max: number): string {
  return min === max ? `${min}` : `${min}~${max}`;
}

function moveItem<T>(list: readonly T[], index: number, delta: number): T[] {
  const target = index + delta;
  if (target < 0 || target >= list.length) return [...list];
  const next = [...list];
  const tmp = next[index];
  next[index] = next[target];
  next[target] = tmp;
  return next;
}

function computeDistributeAssignments(
  cards: readonly CardView[],
  assignmentsByCardId: Readonly<Record<CardId, Seat>>,
): CardAssignment[] {
  return cards
    .filter((c) => assignmentsByCardId[c.id] !== undefined)
    .map((c) => ({ card_id: c.id, target: assignmentsByCardId[c.id] }));
}

function getSelectedPlayHint(
  prompt: Prompt | null,
  state: PromptSessionState,
): PlayableCardHint | null {
  if (
    prompt?.kind.type !== "PlayPhase" ||
    state.activeSkillId !== null ||
    state.selectedCardIds.length !== 1
  ) {
    return null;
  }
  return (
    prompt.kind.playable_cards.find(
      (h) => h.card_id === state.selectedCardIds[0],
    ) ?? null
  );
}

function getCollateralTargetableSeats(
  hint: PlayableCardHint,
  selectedTargets: readonly Seat[],
): Set<Seat> {
  if (selectedTargets.length === 0) {
    return new Set(hint.secondary_targets.map((c) => c.weapon_holder));
  }
  if (selectedTargets.length === 1) {
    const holder = selectedTargets[0];
    const entry = hint.secondary_targets.find(
      (c) => c.weapon_holder === holder,
    );
    return new Set([holder, ...(entry?.valid_slash_targets ?? [])]);
  }
  return new Set([
    ...hint.secondary_targets.map((c) => c.weapon_holder),
    selectedTargets[1],
  ]);
}

function describePromptBanner(
  view: PlayerView,
  prompt: Prompt | null,
  state: PromptSessionState,
  activePlaySkillHint: UsableSkillHint | null,
  activeRespondConversion: RespondSkillHint | null,
  isCollateralTwoStep: boolean,
): string {
  if (!prompt) {
    if (view.active_decision) {
      return `当前等待 ${view.active_decision.seat + 1}号位（${getGeneralName(view.seats[view.active_decision.seat]?.general)}）决策`;
    }
    return "结算推进中...";
  }

  if (activePlaySkillHint) {
    return formatPlaySkillInstruction(
      activePlaySkillHint,
      view,
      state.selectedTargets,
      state.selectedCardIds,
    );
  }

  if (activeRespondConversion) {
    return formatRespondSkillInstruction(activeRespondConversion);
  }

  if (isCollateralTwoStep) {
    if (state.selectedTargets.length === 0) {
      return "借刀杀人（第 1 步）：请点击一名装备武器的角色";
    }
    if (state.selectedTargets.length === 1) {
      return `借刀杀人（第 2 步）：请点击 ${state.selectedTargets[0] + 1}号位 要使用【杀】攻击的目标`;
    }
    return `借刀杀人：已指定 ${state.selectedTargets[0] + 1}号位 → ${state.selectedTargets[1] + 1}号位，点击确认使用`;
  }

  switch (prompt.kind.type) {
    case "PlayPhase":
      return "出牌阶段：请点击手牌选择使用、重铸，或点击结束出牌阶段";
    case "RespondCard": {
      const verb = RESPOND_KIND_META[prompt.kind.respond_kind].verb;
      const cardsText = prompt.kind.required_cards
        .map((c) => `【${CARD_KIND_NAMES[c]}】`)
        .join(" / ");
      if (prompt.kind.dying_ctx) {
        const d = prompt.kind.dying_ctx;
        return `濒死求救：${d.dying_seat + 1}号位需要 ${d.peaches_needed} 个【桃】${d.allow_alcohol ? "（可用【酒】自救）" : ""}`;
      }
      if (prompt.kind.nullify_ctx) {
        const n = prompt.kind.nullify_ctx;
        return `无懈可击窗口：【${CARD_KIND_NAMES[n.trick_kind]}】（第 ${n.depth} 层，当前${n.currently_effective ? "生效" : "已被抵消"}）`;
      }
      const reasonLabel = RESPOND_REASON_NAMES[prompt.kind.reason];
      return `${reasonLabel}：请${verb} ${prompt.kind.min_count}~${prompt.kind.max_count} 张 ${cardsText || "牌"}`;
    }
    case "SelectCards":
      return `${SELECT_CARDS_REASON_NAMES[prompt.kind.reason]}（选 ${prompt.kind.min_count}~${prompt.kind.max_count} 张${prompt.kind.allow_pass ? "，可放弃" : ""}）`;
    case "SelectTargets":
      return `${SELECT_TARGETS_REASON_NAMES[prompt.kind.reason]}（选 ${prompt.kind.min_count}~${prompt.kind.max_count} 名${prompt.kind.allow_pass ? "，可放弃" : ""}）`;
    case "ChooseZoneCard":
      return `${CHOOSE_ZONE_REASON_NAMES[prompt.kind.reason]}（目标：${prompt.kind.target + 1}号位）`;
    case "ChooseTriggerSkill":
      return "是否发动以下触发技能？";
    case "ChooseOption":
      return CHOOSE_OPTION_REASON_NAMES[prompt.kind.reason];
    case "GuanxingArrange":
      return "观星：点击调整牌堆顶 / 牌堆底顺序后确认";
    case "DistributeCards":
      return `分配牌：请为至少 ${prompt.kind.min_assign} 张牌指派目标`;
    case "DraftLord":
    case "DraftOther":
      return "选将阶段";
  }
}

// ---------------------------------------------------------------------------
// Unified View-Model Derivation
// ---------------------------------------------------------------------------

export function derivePromptViewModel(
  view: PlayerView | null,
  rawState: PromptSessionState,
): PromptViewModel {
  if (!view) {
    return {
      promptId: null,
      promptType: null,
      viewerSeat: 0,
      selectableHandIds: new Set<CardId>(),
      selectableEquipIds: new Set<CardId>(),
      usableEquipSkills: [],
      targetableSeats: new Set<Seat>(),
      orderedTargets: [],
      showOrderedTargetBadges: false,
      selectedCardIds: [],
      selectedTargets: [],
      activeSkillId: null,
      activeSkillOption: null,
      hasDraftSelection: false,
      canConfirm: false,
      canRecast: false,
      canPass: false,
      canEndPlayPhase: false,
      banner: "正在同步牌桌状态...",
      confirmLabel: "确认",
      generalPlaySkills: [],
      activePlaySkillOptions: [],
      generalRespondSkills: [],
      respondKind: null,
      nullifyCtx: null,
      dyingCtx: null,
      selectCardsCountLabel: null,
      selectTargetsCountLabel: null,
      externalSelectableCards: [],
      guanxing: null,
      distribute: null,
      draft: null,
      actionError: rawState.actionError,
    };
  }

  const prompt = view.my_prompt;
  const state = syncPromptSession(rawState, prompt);
  const viewerSeat: Seat = view.viewer_seat ?? 0;

  const selectableHandIds = new Set<CardId>();
  const selectableEquipIds = new Set<CardId>();
  let usableEquipSkills: EquipSlotSkillBinding[] = [];
  let targetableSeats = new Set<Seat>();
  let showOrderedTargetBadges = false;
  let canConfirm = false;
  let canRecast = false;
  let canPass = false;
  let confirmLabel = "确认";
  let activePlaySkillOptions: PlaySkillOptionView[] = [];
  let generalRespondSkills: RespondSkillHint[] = [];
  let respondKind: RespondKind | null = null;
  let nullifyCtx: NullifyContext | null = null;
  let dyingCtx: DyingContext | null = null;
  let selectCardsCountLabel: string | null = null;
  let selectTargetsCountLabel: string | null = null;
  let externalSelectableCards: CardView[] = [];
  let guanxing: GuanxingViewModel | null = null;
  let distribute: DistributeViewModel | null = null;
  let draft: DraftViewModel | null = null;

  const activePlaySkillHint = getActivePlaySkillHint(prompt, state);
  const activeRespondConversion = getActiveRespondConversion(prompt, state);
  const selectedPlayHint = getSelectedPlayHint(prompt, state);
  const isCollateralTwoStep = Boolean(
    selectedPlayHint && selectedPlayHint.secondary_targets.length > 0,
  );

  if (prompt?.kind.type === "PlayPhase") {
    usableEquipSkills = prompt.kind.usable_skills
      .filter(
        (s) =>
          s.source === "Equipment" &&
          s.equip_slot !== null &&
          (state.activeSkillId === null || state.activeSkillId === s.skill_id),
      )
      .map((s) => ({
        slot: s.equip_slot!,
        skillId: s.skill_id,
        active: state.activeSkillId === s.skill_id,
      }));

    if (activePlaySkillHint !== null) {
      for (const card of view.my_hand) {
        if (
          isCardSelectableForSkillHint(
            activePlaySkillHint,
            card,
            view,
            viewerSeat,
            state.selectedCardIds,
            state.selectedTargets,
            state.activeSkillOption,
          )
        ) {
          selectableHandIds.add(card.id);
        }
      }
      for (const eqCard of getViewerEquipCards(view, viewerSeat)) {
        if (
          isCardSelectableForSkillHint(
            activePlaySkillHint,
            eqCard,
            view,
            viewerSeat,
            state.selectedCardIds,
            state.selectedTargets,
            state.activeSkillOption,
          )
        ) {
          selectableEquipIds.add(eqCard.id);
        }
      }

      showOrderedTargetBadges = activePlaySkillHint.ordered_targets;
      targetableSeats = getEligibleTargetsForSkillHint(
        activePlaySkillHint,
        view,
        viewerSeat,
        state.selectedCardIds,
        state.selectedTargets,
        state.activeSkillOption,
      );
      canConfirm = canConfirmSkillHint(
        activePlaySkillHint,
        view,
        viewerSeat,
        state.selectedCardIds,
        state.selectedTargets,
        state.activeSkillOption,
      );
      canRecast = canRecastSkillHint(
        activePlaySkillHint,
        state.selectedCardIds,
        state.activeSkillOption,
      );

      if (activePlaySkillHint.options.length > 0) {
        const selectedOpt =
          state.activeSkillOption ?? activePlaySkillHint.options[0].option;
        activePlaySkillOptions = activePlaySkillHint.options.map((opt) => ({
          option: opt.option,
          label: formatPlaySkillOptionLabel(
            activePlaySkillHint.skill_id,
            opt.option,
          ),
          selected: selectedOpt === opt.option,
        }));
      }
    } else {
      for (const h of prompt.kind.playable_cards) {
        if (view.my_hand.some((c) => c.id === h.card_id)) {
          selectableHandIds.add(h.card_id);
        }
      }
      if (selectedPlayHint) {
        if (isCollateralTwoStep) {
          showOrderedTargetBadges = true;
          targetableSeats = getCollateralTargetableSeats(
            selectedPlayHint,
            state.selectedTargets,
          );
          if (state.selectedTargets.length === 2) {
            const entry = selectedPlayHint.secondary_targets.find(
              (c) => c.weapon_holder === state.selectedTargets[0],
            );
            canConfirm = Boolean(
              entry?.valid_slash_targets.includes(state.selectedTargets[1]),
            );
          }
        } else {
          targetableSeats = new Set(selectedPlayHint.valid_targets);
          canConfirm =
            state.selectedTargets.length >= selectedPlayHint.min_targets &&
            state.selectedTargets.length <= selectedPlayHint.max_targets &&
            state.selectedTargets.every((t) =>
              selectedPlayHint.valid_targets.includes(t),
            );
        }
        canRecast = selectedPlayHint.can_recast;
      }
    }

    confirmLabel = activePlaySkillHint
      ? `发动【${SKILL_DICT[activePlaySkillHint.skill_id].name}】`
      : "确认使用";
  } else if (prompt?.kind.type === "RespondCard") {
    const kind = prompt.kind;
    respondKind = kind.respond_kind;
    nullifyCtx = kind.nullify_ctx;
    dyingCtx = kind.dying_ctx;
    canPass = kind.allow_pass;
    generalRespondSkills = kind.usable_skills.filter(
      (c) => c.source === "General",
    );
    usableEquipSkills = kind.usable_skills
      .filter(
        (c) =>
          c.source === "Equipment" &&
          c.equip_slot !== null &&
          (state.activeSkillId === null || state.activeSkillId === c.skill_id),
      )
      .map((c) => ({
        slot: c.equip_slot!,
        skillId: c.skill_id,
        active: state.activeSkillId === c.skill_id,
      }));

    if (activeRespondConversion !== null) {
      const eligible = new Set(activeRespondConversion.eligible_cards);
      for (const card of view.my_hand) {
        if (eligible.has(card.id)) selectableHandIds.add(card.id);
      }
      for (const eqCard of getViewerEquipCards(view, viewerSeat)) {
        if (eligible.has(eqCard.id)) selectableEquipIds.add(eqCard.id);
      }
      canConfirm =
        state.selectedCardIds.length === activeRespondConversion.card_count &&
        state.selectedCardIds.every((id) => eligible.has(id));
      confirmLabel = `发动【${SKILL_DICT[activeRespondConversion.skill_id].name}】`;
    } else {
      const selectable = new Set(kind.selectable_cards);
      for (const card of view.my_hand) {
        if (selectable.has(card.id)) selectableHandIds.add(card.id);
      }
      for (const eqCard of getViewerEquipCards(view, viewerSeat)) {
        if (selectable.has(eqCard.id)) selectableEquipIds.add(eqCard.id);
      }
      canConfirm =
        state.selectedCardIds.length >= kind.min_count &&
        state.selectedCardIds.length <= kind.max_count &&
        state.selectedCardIds.every((id) => selectable.has(id));
      confirmLabel = `确认${RESPOND_KIND_META[kind.respond_kind].verb}`;
    }
  } else if (prompt?.kind.type === "SelectCards") {
    const kind = prompt.kind;
    const selectable = new Set(kind.selectable_cards);
    const handIds = new Set(view.my_hand.map((c) => c.id));
    for (const card of view.my_hand) {
      if (selectable.has(card.id)) selectableHandIds.add(card.id);
    }
    for (const eqCard of getViewerEquipCards(view, viewerSeat)) {
      if (selectable.has(eqCard.id)) selectableEquipIds.add(eqCard.id);
    }
    externalSelectableCards = view.processing_zone
      .map((pc) => pc.card)
      .filter((c) => selectable.has(c.id) && !handIds.has(c.id));

    canConfirm =
      state.selectedCardIds.length >= kind.min_count &&
      state.selectedCardIds.length <= kind.max_count &&
      state.selectedCardIds.every((id) => selectable.has(id));
    canPass = kind.allow_pass;
    selectCardsCountLabel = formatCountRange(kind.min_count, kind.max_count);
    confirmLabel = `确认选牌 (${state.selectedCardIds.length}/${selectCardsCountLabel})`;
  } else if (prompt?.kind.type === "SelectTargets") {
    const kind = prompt.kind;
    targetableSeats = new Set(kind.eligible_targets);
    canConfirm =
      state.selectedTargets.length >= kind.min_count &&
      state.selectedTargets.length <= kind.max_count &&
      state.selectedTargets.every((s) => targetableSeats.has(s));
    canPass = kind.allow_pass;
    selectTargetsCountLabel = formatCountRange(kind.min_count, kind.max_count);
    confirmLabel = `确认目标 (${state.selectedTargets.length}/${selectTargetsCountLabel})`;
  } else if (prompt?.kind.type === "ChooseTriggerSkill") {
    canPass = true;
  } else if (prompt?.kind.type === "GuanxingArrange") {
    const kind = prompt.kind;
    guanxing = {
      top: state.guanxingTop,
      bottom: state.guanxingBottom,
      cardsById: new Map(kind.cards.map((c) => [c.id, c])),
    };
    canConfirm =
      state.guanxingTop.length + state.guanxingBottom.length ===
      kind.cards.length;
    confirmLabel = "确认观星排列";
  } else if (prompt?.kind.type === "DistributeCards") {
    const kind = prompt.kind;
    const assignments = computeDistributeAssignments(
      kind.cards,
      state.distributeAssignments,
    );
    const distinctTargetCount = new Set(assignments.map((a) => a.target)).size;
    const countOk =
      assignments.length >= kind.min_assign &&
      assignments.length <= kind.max_assign;
    const targetsExceeded =
      kind.max_targets > 0 && distinctTargetCount > kind.max_targets;
    distribute = {
      cards: kind.cards,
      eligibleTargets: kind.eligible_targets,
      assignmentsByCardId: state.distributeAssignments,
      assignedCount: assignments.length,
      minAssign: kind.min_assign,
      maxAssign: kind.max_assign,
      maxTargets: kind.max_targets,
      targetsExceeded,
    };
    canConfirm = countOk && !targetsExceeded;
    confirmLabel = "确认分配";
  } else if (prompt?.kind.type === "DraftLord") {
    draft = {
      isLord: true,
      candidates: prompt.kind.candidates,
      lordGeneral: null,
    };
  } else if (prompt?.kind.type === "DraftOther") {
    draft = {
      isLord: false,
      candidates: prompt.kind.candidates,
      lordGeneral: prompt.kind.lord_general,
    };
  }

  const banner = describePromptBanner(
    view,
    prompt,
    state,
    activePlaySkillHint,
    activeRespondConversion,
    isCollateralTwoStep,
  );

  return {
    promptId: prompt?.id ?? null,
    promptType: prompt?.kind.type ?? null,
    viewerSeat,
    selectableHandIds,
    selectableEquipIds,
    usableEquipSkills,
    targetableSeats,
    orderedTargets: state.selectedTargets,
    showOrderedTargetBadges,
    selectedCardIds: state.selectedCardIds,
    selectedTargets: state.selectedTargets,
    activeSkillId: state.activeSkillId,
    activeSkillOption: state.activeSkillOption,
    hasDraftSelection:
      state.selectedCardIds.length > 0 ||
      state.selectedTargets.length > 0 ||
      state.activeSkillId !== null,
    canConfirm,
    canRecast,
    canPass,
    canEndPlayPhase: prompt?.kind.type === "PlayPhase",
    banner,
    confirmLabel,
    generalPlaySkills:
      prompt?.kind.type === "PlayPhase"
        ? prompt.kind.usable_skills.filter((s) => s.source === "General")
        : [],
    activePlaySkillOptions,
    generalRespondSkills,
    respondKind,
    nullifyCtx,
    dyingCtx,
    selectCardsCountLabel,
    selectTargetsCountLabel,
    externalSelectableCards,
    guanxing,
    distribute,
    draft,
    actionError: state.actionError,
  };
}

// ---------------------------------------------------------------------------
// State Transitions
// ---------------------------------------------------------------------------

export function toggleSkill(
  view: PlayerView,
  rawState: PromptSessionState,
  skillId: SkillId,
): PromptSessionState {
  const prompt = view.my_prompt;
  if (!prompt) return rawState;
  const state = syncPromptSession(rawState, prompt);

  if (prompt.kind.type === "PlayPhase") {
    const hint = prompt.kind.usable_skills.find((s) => s.skill_id === skillId);
    if (!hint) return state;
    if (state.activeSkillId === skillId) {
      return {
        ...state,
        activeSkillId: null,
        activeSkillOption: null,
        selectedCardIds: [],
        selectedTargets: [],
      };
    }
    return {
      ...state,
      activeSkillId: skillId,
      activeSkillOption: hint.options.length > 0 ? hint.options[0].option : null,
      selectedCardIds: [],
      selectedTargets: [],
    };
  }

  if (prompt.kind.type === "RespondCard") {
    const hint = prompt.kind.usable_skills.find((c) => c.skill_id === skillId);
    if (!hint) return state;
    if (state.activeSkillId === skillId) {
      return {
        ...state,
        activeSkillId: null,
        activeSkillOption: null,
        selectedCardIds: [],
        selectedTargets: [],
      };
    }
    return {
      ...state,
      activeSkillId: skillId,
      activeSkillOption: null,
      selectedCardIds: [],
      selectedTargets: [],
    };
  }

  return state;
}

export function selectSkillOption(
  view: PlayerView,
  rawState: PromptSessionState,
  option: number,
): PromptSessionState {
  const prompt = view.my_prompt;
  if (!prompt || prompt.kind.type !== "PlayPhase") return rawState;
  const state = syncPromptSession(rawState, prompt);
  const hint = getActivePlaySkillHint(prompt, state);
  if (!hint || !hint.options.some((o) => o.option === option)) {
    return state;
  }
  return {
    ...state,
    activeSkillOption: option,
    selectedCardIds: [],
    selectedTargets: [],
  };
}

export function toggleCard(
  view: PlayerView,
  rawState: PromptSessionState,
  cardId: CardId,
): PromptSessionState {
  const prompt = view.my_prompt;
  if (!prompt) return rawState;
  const state = syncPromptSession(rawState, prompt);
  const viewerSeat: Seat = view.viewer_seat ?? 0;

  if (prompt.kind.type === "PlayPhase") {
    const activeHint = getActivePlaySkillHint(prompt, state);
    if (activeHint !== null) {
      const prev = state.selectedCardIds;
      let nextCards: CardId[];
      if (prev.includes(cardId)) {
        nextCards = prev.filter((id) => id !== cardId);
      } else {
        const card = findViewerCard(view, viewerSeat, cardId);
        if (
          !card ||
          !isCardSelectableForSkillHint(
            activeHint,
            card,
            view,
            viewerSeat,
            prev,
            state.selectedTargets,
            state.activeSkillOption,
          )
        ) {
          return state;
        }
        const maxCount = getCardSelectionMaxForSkillHint(
          activeHint,
          view,
          state.selectedTargets,
        );
        if (maxCount <= 0) return state;
        if (maxCount <= 1) {
          nextCards = [cardId];
        } else if (prev.length < maxCount) {
          nextCards = [...prev, cardId];
        } else {
          return state;
        }
      }
      const nextTargets = pruneTargetsForSkillHint(
        activeHint,
        view,
        viewerSeat,
        nextCards,
        state.selectedTargets,
        state.activeSkillOption,
      );
      return {
        ...state,
        selectedCardIds: nextCards,
        selectedTargets: nextTargets,
      };
    }

    const playable = prompt.kind.playable_cards.some(
      (h) => h.card_id === cardId,
    );
    if (!playable) return state;
    if (state.selectedCardIds.includes(cardId)) {
      return {
        ...state,
        selectedCardIds: [],
        selectedTargets: [],
      };
    }
    return {
      ...state,
      selectedCardIds: [cardId],
      selectedTargets: [],
    };
  }

  if (prompt.kind.type === "RespondCard") {
    const activeConv = getActiveRespondConversion(prompt, state);
    const eligible = activeConv
      ? activeConv.eligible_cards
      : prompt.kind.selectable_cards;
    const maxCount = activeConv ? activeConv.card_count : prompt.kind.max_count;
    const prev = state.selectedCardIds;
    if (prev.includes(cardId)) {
      return { ...state, selectedCardIds: prev.filter((id) => id !== cardId) };
    }
    if (!eligible.includes(cardId) || maxCount <= 0) {
      return state;
    }
    if (maxCount <= 1) {
      return { ...state, selectedCardIds: [cardId] };
    }
    if (prev.length < maxCount) {
      return { ...state, selectedCardIds: [...prev, cardId] };
    }
    return state;
  }

  if (prompt.kind.type === "SelectCards") {
    const prev = state.selectedCardIds;
    if (prev.includes(cardId)) {
      return { ...state, selectedCardIds: prev.filter((id) => id !== cardId) };
    }
    if (
      !prompt.kind.selectable_cards.includes(cardId) ||
      prompt.kind.max_count <= 0
    ) {
      return state;
    }
    if (prompt.kind.max_count <= 1) {
      return { ...state, selectedCardIds: [cardId] };
    }
    if (prev.length < prompt.kind.max_count) {
      return { ...state, selectedCardIds: [...prev, cardId] };
    }
    return state;
  }

  return state;
}

export function toggleTarget(
  view: PlayerView,
  rawState: PromptSessionState,
  seat: Seat,
): PromptSessionState {
  const prompt = view.my_prompt;
  if (!prompt) return rawState;
  const state = syncPromptSession(rawState, prompt);
  const vm = derivePromptViewModel(view, state);

  if (!vm.targetableSeats.has(seat) && !state.selectedTargets.includes(seat)) {
    return state;
  }

  const activePlaySkillHint = getActivePlaySkillHint(prompt, state);
  if (activePlaySkillHint !== null) {
    const prev = state.selectedTargets;
    const maxTargets = getEffectiveMaxTargets(
      activePlaySkillHint,
      state.selectedCardIds,
    );
    let nextTargets: Seat[];
    if (prev.includes(seat)) {
      const remaining = prev.filter((s) => s !== seat);
      if (
        activePlaySkillHint.ordered_targets &&
        activePlaySkillHint.secondary_valid_targets.length > 0 &&
        prev[0] === seat &&
        remaining.length > 0
      ) {
        const { baseValidTargets } = resolveSkillMode(
          activePlaySkillHint,
          state.activeSkillOption,
        );
        nextTargets = baseValidTargets.includes(remaining[0]) ? remaining : [];
      } else {
        nextTargets = remaining;
      }
    } else if (maxTargets <= 0) {
      return state;
    } else if (maxTargets === 1) {
      nextTargets = [seat];
    } else if (prev.length < maxTargets) {
      nextTargets = [...prev, seat];
    } else {
      return state;
    }

    let nextCards = [...state.selectedCardIds];
    if (activePlaySkillHint.card_count_rule === "TargetHandDiff") {
      const req = getRequiredCardCount(activePlaySkillHint, view, nextTargets);
      if (req !== null && nextCards.length > req.max) {
        nextCards = nextCards.slice(0, req.max);
      }
    }
    return {
      ...state,
      selectedTargets: nextTargets,
      selectedCardIds: nextCards,
    };
  }

  const selectedPlayHint = getSelectedPlayHint(prompt, state);
  if (selectedPlayHint && selectedPlayHint.secondary_targets.length > 0) {
    const prev = state.selectedTargets;
    if (prev.length === 0) {
      return { ...state, selectedTargets: [seat] };
    }
    if (prev.length === 1) {
      if (prev[0] === seat) {
        return { ...state, selectedTargets: [] };
      }
      return { ...state, selectedTargets: [prev[0], seat] };
    }
    if (prev[1] === seat) {
      return { ...state, selectedTargets: [prev[0]] };
    }
    if (prev[0] === seat) {
      return { ...state, selectedTargets: [] };
    }
    return { ...state, selectedTargets: [seat] };
  }

  if (selectedPlayHint) {
    const prev = state.selectedTargets;
    if (prev.includes(seat)) {
      return {
        ...state,
        selectedTargets: prev.filter((s) => s !== seat),
      };
    }
    if (selectedPlayHint.max_targets <= 0) return state;
    if (selectedPlayHint.max_targets === 1) {
      return { ...state, selectedTargets: [seat] };
    }
    if (prev.length < selectedPlayHint.max_targets) {
      return { ...state, selectedTargets: [...prev, seat] };
    }
  }

  if (prompt.kind.type === "SelectTargets") {
    const prev = state.selectedTargets;
    if (prev.includes(seat)) {
      return {
        ...state,
        selectedTargets: prev.filter((s) => s !== seat),
      };
    }
    if (prompt.kind.max_count <= 0) return state;
    if (prompt.kind.max_count === 1) {
      return { ...state, selectedTargets: [seat] };
    }
    if (prev.length < prompt.kind.max_count) {
      return { ...state, selectedTargets: [...prev, seat] };
    }
  }

  return state;
}

export function guanxingMoveCard(
  view: PlayerView,
  rawState: PromptSessionState,
  cardId: CardId,
  direction: GuanxingMoveDirection,
): PromptSessionState {
  const prompt = view.my_prompt;
  if (!prompt || prompt.kind.type !== "GuanxingArrange") return rawState;
  const state = syncPromptSession(rawState, prompt);

  const topIdx = state.guanxingTop.indexOf(cardId);
  const bottomIdx = state.guanxingBottom.indexOf(cardId);

  if (direction === "left" || direction === "right") {
    const delta = direction === "left" ? -1 : 1;
    if (topIdx !== -1) {
      return {
        ...state,
        guanxingTop: moveItem(state.guanxingTop, topIdx, delta),
      };
    }
    if (bottomIdx !== -1) {
      return {
        ...state,
        guanxingBottom: moveItem(state.guanxingBottom, bottomIdx, delta),
      };
    }
    return state;
  }

  if (direction === "toBottom") {
    if (topIdx === -1) return state;
    return {
      ...state,
      guanxingTop: state.guanxingTop.filter((id) => id !== cardId),
      guanxingBottom: [...state.guanxingBottom, cardId],
    };
  }

  if (direction === "toTop") {
    if (bottomIdx === -1) return state;
    return {
      ...state,
      guanxingBottom: state.guanxingBottom.filter((id) => id !== cardId),
      guanxingTop: [...state.guanxingTop, cardId],
    };
  }

  return state;
}

export function toggleDistributeAssignment(
  view: PlayerView,
  rawState: PromptSessionState,
  cardId: CardId,
  target: Seat,
): PromptSessionState {
  const prompt = view.my_prompt;
  if (!prompt || prompt.kind.type !== "DistributeCards") return rawState;
  const state = syncPromptSession(rawState, prompt);

  if (
    !prompt.kind.cards.some((c) => c.id === cardId) ||
    !prompt.kind.eligible_targets.includes(target)
  ) {
    return state;
  }

  if (state.distributeAssignments[cardId] === target) {
    const next = { ...state.distributeAssignments };
    delete next[cardId];
    return { ...state, distributeAssignments: next };
  }

  return {
    ...state,
    distributeAssignments: {
      ...state.distributeAssignments,
      [cardId]: target,
    },
  };
}

// ---------------------------------------------------------------------------
// Action Builders
// ---------------------------------------------------------------------------

export function buildConfirmAction(
  view: PlayerView,
  rawState: PromptSessionState,
): PromptSubmission | null {
  const prompt = view.my_prompt;
  if (!prompt) return null;
  const state = syncPromptSession(rawState, prompt);
  const vm = derivePromptViewModel(view, state);
  if (!vm.canConfirm) return null;

  if (prompt.kind.type === "PlayPhase") {
    const activePlaySkillHint = getActivePlaySkillHint(prompt, state);
    if (activePlaySkillHint !== null) {
      return {
        promptId: prompt.id,
        action: buildActionForSkillHint(
          activePlaySkillHint,
          state.selectedCardIds,
          state.selectedTargets,
          state.activeSkillOption,
          false,
        ),
      };
    }
    const selectedPlayHint = getSelectedPlayHint(prompt, state);
    if (!selectedPlayHint) return null;
    return {
      promptId: prompt.id,
      action: {
        type: "UseCard",
        cards: [selectedPlayHint.card_id],
        targets: [...state.selectedTargets],
        as_card: null,
        recast: false,
        skill_id: null,
      },
    };
  }

  if (prompt.kind.type === "RespondCard") {
    const activeConv = getActiveRespondConversion(prompt, state);
    if (activeConv !== null) {
      return {
        promptId: prompt.id,
        action: {
          type: "SubmitResponse",
          cards: [...state.selectedCardIds],
          as_card: activeConv.output_kind,
          skill_id: activeConv.skill_id,
        },
      };
    }
    return {
      promptId: prompt.id,
      action: {
        type: "SubmitResponse",
        cards: [...state.selectedCardIds],
        as_card: null,
        skill_id: null,
      },
    };
  }

  if (prompt.kind.type === "SelectCards") {
    return {
      promptId: prompt.id,
      action: {
        type: "ConfirmCards",
        cards: [...state.selectedCardIds],
      },
    };
  }

  if (prompt.kind.type === "SelectTargets") {
    return {
      promptId: prompt.id,
      action: {
        type: "ConfirmTargets",
        targets: [...state.selectedTargets],
      },
    };
  }

  if (prompt.kind.type === "GuanxingArrange") {
    return {
      promptId: prompt.id,
      action: {
        type: "SubmitGuanxing",
        top: [...state.guanxingTop],
        bottom: [...state.guanxingBottom],
      },
    };
  }

  if (prompt.kind.type === "DistributeCards") {
    return {
      promptId: prompt.id,
      action: {
        type: "SubmitDistribution",
        assignments: computeDistributeAssignments(
          prompt.kind.cards,
          state.distributeAssignments,
        ),
      },
    };
  }

  return null;
}

export function buildPickGeneralAction(
  view: PlayerView,
  generalId: GeneralId,
): PromptSubmission | null {
  const prompt = view.my_prompt;
  if (
    !prompt ||
    (prompt.kind.type !== "DraftLord" && prompt.kind.type !== "DraftOther")
  ) {
    return null;
  }
  if (!prompt.kind.candidates.includes(generalId)) {
    return null;
  }
  return {
    promptId: prompt.id,
    action: { type: "PickGeneral", general_id: generalId },
  };
}

export function buildPickZoneCardAction(
  view: PlayerView,
  pick: ZoneCardPick,
): PromptSubmission | null {
  const prompt = view.my_prompt;
  if (!prompt || prompt.kind.type !== "ChooseZoneCard") {
    return null;
  }
  const kind = prompt.kind;
  if (pick.zone === "Hand") {
    if (!kind.allow_hand || !kind.hand_slots.includes(pick.slot)) return null;
  } else if (pick.zone === "Equip") {
    if (!kind.allow_equip || !kind.equips.some((e) => e.slot === pick.slot)) {
      return null;
    }
  } else if (pick.zone === "Judge") {
    if (
      !kind.allow_judge ||
      pick.index < 0 ||
      pick.index >= kind.judge_zone.length
    ) {
      return null;
    }
  }
  return {
    promptId: prompt.id,
    action: { type: "PickZoneCard", pick },
  };
}

export function buildTriggerSkillAction(
  view: PlayerView,
  skillId: SkillId,
): PromptSubmission | null {
  const prompt = view.my_prompt;
  if (!prompt || prompt.kind.type !== "ChooseTriggerSkill") {
    return null;
  }
  if (!prompt.kind.options.some((o) => o.skill_id === skillId)) {
    return null;
  }
  return {
    promptId: prompt.id,
    action: { type: "TriggerSkill", skill_id: skillId },
  };
}

export function buildSelectOptionAction(
  view: PlayerView,
  optionIndex: number,
): PromptSubmission | null {
  const prompt = view.my_prompt;
  if (!prompt || prompt.kind.type !== "ChooseOption") {
    return null;
  }
  if (!prompt.kind.options.some((o) => o.index === optionIndex)) {
    return null;
  }
  return {
    promptId: prompt.id,
    action: { type: "SelectOption", option_index: optionIndex },
  };
}

export function buildPassAction(
  view: PlayerView,
  rawState: PromptSessionState,
): PromptSubmission | null {
  const prompt = view.my_prompt;
  if (!prompt) return null;
  const vm = derivePromptViewModel(view, rawState);
  if (!vm.canPass) return null;
  return {
    promptId: prompt.id,
    action: { type: "Pass" },
  };
}

export function buildRecastAction(
  view: PlayerView,
  rawState: PromptSessionState,
): PromptSubmission | null {
  const prompt = view.my_prompt;
  if (!prompt || prompt.kind.type !== "PlayPhase") return null;
  const state = syncPromptSession(rawState, prompt);
  const activePlaySkillHint = getActivePlaySkillHint(prompt, state);
  if (
    activePlaySkillHint !== null &&
    canRecastSkillHint(
      activePlaySkillHint,
      state.selectedCardIds,
      state.activeSkillOption,
    )
  ) {
    return {
      promptId: prompt.id,
      action: buildActionForSkillHint(
        activePlaySkillHint,
        state.selectedCardIds,
        [],
        state.activeSkillOption,
        true,
      ),
    };
  }
  const selectedPlayHint = getSelectedPlayHint(prompt, state);
  if (!selectedPlayHint?.can_recast) return null;
  return {
    promptId: prompt.id,
    action: {
      type: "UseCard",
      cards: [selectedPlayHint.card_id],
      targets: [],
      as_card: null,
      recast: true,
      skill_id: null,
    },
  };
}

export function buildEndPlayPhaseAction(
  view: PlayerView,
): PromptSubmission | null {
  const prompt = view.my_prompt;
  if (!prompt || prompt.kind.type !== "PlayPhase") return null;
  return {
    promptId: prompt.id,
    action: { type: "EndPlayPhase" },
  };
}
