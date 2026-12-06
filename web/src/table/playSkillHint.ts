import type {
  Action,
  CardId,
  CardView,
  PlayerView,
  Seat,
  UsableSkillHint,
} from "../generated/protocol";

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

export interface ResolvedSkillMode {
  eligibleCards: readonly CardId[];
  baseValidTargets: readonly Seat[];
  resolvedOption: number | null;
}

export function resolveSkillMode(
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

export function getRequiredCardCount(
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

export function getEffectiveMaxTargets(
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

export function isRangeBypassSatisfied(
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
        .map((id) => findViewerCard(view, viewerSeat, id)?.card)
        .filter((c): c is CardView => c !== undefined);
      return (
        cards.length === selectedCardIds.length &&
        cards.every((c) => c.color === "Red")
      );
    }
    case "AnyCardDiamond": {
      return selectedCardIds.some(
        (id) => findViewerCard(view, viewerSeat, id)?.card.suit === "Diamond",
      );
    }
  }
}

export function getEligibleTargetsForSkillHint(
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

export function isCardSelectableForSkillHint(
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
    return first !== null && first.card.suit === card.suit;
  }
  return true;
}

export function getCardSelectionMaxForSkillHint(
  hint: UsableSkillHint,
  view: PlayerView,
  selectedTargets: readonly Seat[],
): number {
  const req = getRequiredCardCount(hint, view, selectedTargets);
  return req !== null ? req.max : hint.max_cards;
}

export function canConfirmSkillHint(
  hint: UsableSkillHint,
  view: PlayerView,
  viewerSeat: Seat,
  selectedCardIds: readonly CardId[],
  selectedTargets: readonly Seat[],
  option: number | null,
): boolean {
  const { eligibleCards, baseValidTargets } = resolveSkillMode(hint, option);

  // 1. Validate cards
  for (const id of selectedCardIds) {
    if (!eligibleCards.includes(id)) return false;
  }
  if (hint.same_suit && selectedCardIds.length >= 2) {
    const first = findViewerCard(view, viewerSeat, selectedCardIds[0]);
    if (!first) return false;
    for (let i = 1; i < selectedCardIds.length; i++) {
      const cur = findViewerCard(view, viewerSeat, selectedCardIds[i]);
      if (!cur || cur.card.suit !== first.card.suit) return false;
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

  // 2. Validate targets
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

export function canRecastSkillHint(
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

export function buildActionForSkillHint(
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
