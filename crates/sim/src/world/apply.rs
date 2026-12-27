//! Разбор команд игрока: `World::apply` — единственная точка, где внешняя
//! `Command` превращается в изменение мира (фаза команд тика).

use super::issue::MovePlacement;
use super::*;

impl World {
    pub(super) fn apply(&mut self, cmd: &Command) {
        match cmd {
            Command::Spawn { owner, class, pos } => {
                // Неизвестный класс или нехватка ресурсов — команда
                // игнорируется целиком (без частичного списания).
                // В ПЕСОЧНИЦЕ редактора цены нет: палитра оригинала зовёт
                // `WriteNew` мимо `ApplyCost` (`editor-parity.md` §5).
                let price = self.classes.get(*class as usize).map(|c| c.price);
                if self.sandbox {
                    if price.is_some() {
                        self.spawn(*owner, *class, *pos);
                    }
                    return;
                }
                if let Some(price) = price {
                    if self.try_pay(*owner, price) {
                        // `_unit_ApplyCostByID`, ветка «не здание»
                        // (unit.script:5754-5759). Прямой спавн — наш
                        // редакторский путь найма, но платит он ту же цену,
                        // что очередь постройки, и в ту же корзину.
                        self.stat_mut(*owner)
                            .add_spent(crate::stats::Spend::Units, &price, 1);
                        self.spawn(*owner, *class, *pos);
                    }
                }
            }
            Command::PlaceBuilding { owner, class, pos } => {
                // Порядок как у Spawn: сначала проверка места (без эффектов),
                // потом оплата — частичных списаний быть не должно. Вердикт
                // считает та же can_place_building, по которой клиент рисует
                // превью: одна проверка на команду и на превью.
                if self.can_place_building(*owner, *class, *pos).is_err() {
                    return;
                }
                // Песочница редактора: здание появляется готовым и БЕСПЛАТНО
                // (`onmousemove.inc:110-133`; `editor-parity.md` §5, §10 п. 10).
                if self.sandbox {
                    let _ = self.place_building(*owner, *class, self.map.clamp(*pos));
                    return;
                }
                let price = self.building_classes[*class as usize].price;
                if self.try_pay(*owner, price) {
                    // `_unit_ApplyCostByID`, ветка `bbuilding`
                    // (unit.script:5745-5750).
                    self.stat_mut(*owner)
                        .add_spent(crate::stats::Spend::Buildings, &price, 1);
                    let _ = self.place_building(*owner, *class, self.map.clamp(*pos));
                }
            }
            Command::Construct {
                owner,
                class,
                pos,
                builders,
            } => construction::construct(self, *owner, *class, *pos, builders, true),
            Command::Build { units, target } => {
                construction::order_units_to_build(self, *target, units, true)
            }
            Command::Produce {
                buildings,
                class,
                amount,
            } => production::produce(self, buildings, *class, *amount),
            Command::CancelProduce {
                buildings,
                class,
                amount,
            } => production::cancel(self, buildings, *class, *amount),
            Command::SetRally { buildings, pos } => {
                let pos = self.map.clamp(*pos);
                for id in buildings {
                    if self.building(*id).is_some() {
                        // Вызов из интерфейса идёт с `checkFlag = True`
                        // (`SelectedUnitsSetRallyPoint`,
                        // gui/menu.inc/onmousedown.inc:14), а условие
                        // `(not checkFlag) or gObjProp[...].bcansetrally`
                        // (unit.script:11755) зданию без `bcansetrally` не
                        // делает НИЧЕГО — ни точки, ни флага.
                        let class = self.buildings[id.index as usize].class;
                        if !self.building_classes[class as usize].can_set_rally() {
                            continue;
                        }
                        // `TObj.brally := setRally` вместе с `rallyx/rallyy`
                        // (`_unit_SetRallyPoint`, unit.script:11757-11761).
                        // Флаг взводится ВСЕГДА, даже если игрок ткнул ровно в
                        // точку выхода: он про «игрок точку ставил», а не про
                        // то, сдвинулась ли она.
                        self.buildings[id.index as usize].rally = pos;
                        // `TObj.rallytmpx := posx` там же (readrally.inc:
                        // 31-32): приказ игрока сбрасывает накопленный сдвиг,
                        // первый же новобранец идёт ровно в ткнутую точку.
                        self.buildings[id.index as usize].rally_tmp = pos;
                        self.buildings[id.index as usize].rally_set = true;
                    }
                }
            }
            Command::Move {
                units,
                goal,
                attack,
                dir,
            } => self.order_move(units, *goal, *dir, *attack, MovePlacement::Player, true),
            Command::Gather { units, node } => self.order_gather(units, *node, true),
            Command::Enqueue { units, order } => match order {
                crate::command::OrderRequest::Move { goal, attack, dir } => {
                    self.order_move(units, *goal, *dir, *attack, MovePlacement::Player, false)
                }
                crate::command::OrderRequest::Attack { target } => {
                    self.order_attack(units, *target, false)
                }
                crate::command::OrderRequest::Gather { node } => {
                    self.order_gather(units, *node, false)
                }
                crate::command::OrderRequest::AttackPoint { point } => {
                    self.order_attack_point(units, *point, false)
                }
                crate::command::OrderRequest::Guard { target } => {
                    self.order_guard(units, *target, false)
                }
                // Shift по зданию (onmousedown.inc:730, 737, 253): та же
                // функция, что и без Shift, но с `bClearOrders = False`.
                crate::command::OrderRequest::Build { target } => {
                    construction::order_units_to_build(self, *target, units, false)
                }
                crate::command::OrderRequest::Repair { target } => {
                    construction::order_units_to_repair(self, *target, units, false)
                }
                crate::command::OrderRequest::GoInside { target } => {
                    crate::mine::order_go_inside(self, units, *target, false)
                }
                crate::command::OrderRequest::Construct { owner, class, pos } => {
                    construction::construct(self, *owner, *class, *pos, units, false)
                }
                crate::command::OrderRequest::Landing { goal, dir } => {
                    self.order_move(units, *goal, *dir, false, MovePlacement::Landing, false)
                }
                crate::command::OrderRequest::Board { target } => {
                    crate::transport::order_board(self, units, *target, false)
                }
            },
            Command::Demolish {
                owner,
                units,
                buildings,
            } => crate::demolish::run(self, *owner, units, buildings),
            Command::GoInside { units, target } => {
                crate::mine::order_go_inside(self, units, *target, true)
            }
            Command::ExitUnits { buildings, amount } => {
                crate::mine::order_exit(self, buildings, *amount)
            }
            Command::Landing { units, goal, dir } => {
                self.order_move(units, *goal, *dir, false, MovePlacement::Landing, true)
            }
            Command::Board { units, target } => {
                crate::transport::order_board(self, units, *target, true)
            }
            Command::UnloadAll { units } => crate::transport::unload_all(self, units),
            Command::Upgrade { buildings, upgrade } => {
                crate::upgrade::make(self, buildings, *upgrade)
            }
            Command::CancelUpgrade { buildings } => crate::upgrade::cancel(self, buildings),
            Command::UpgradeUnit { units, upgrade } => {
                crate::upgrade::make_unit(self, units, *upgrade)
            }
            Command::CancelUnitUpgrade { units, upgrade } => {
                crate::upgrade::cancel_unit(self, units, *upgrade)
            }
            Command::Trade {
                market,
                sell,
                buy,
                amount,
            } => {
                let _ = crate::market::trade(self, *market, *sell, *buy, *amount);
            }
            Command::SeedField { buildings } => {
                for id in buildings {
                    if self.building(*id).is_some() {
                        crate::field::seed(self, id.index as usize);
                    }
                }
            }
            Command::Stop { units } => self.stop_units(units),
            // `_unit_ClearOrders` без `_unit_SetSTO(0)` — цель остаётся
            // (кирпич N-K123, см. [`Command::ClearOrders`]).
            Command::ClearOrders { units } => {
                for id in units {
                    if let Some(u) = self.unit_mut(*id) {
                        crate::orders::clear_orders(u);
                    }
                }
            }
            // «Стоп» ЗДАНИЯМ: из всех построек его слушает только башня
            // (`readstop.inc:19-20`) — см. [`Command::StopBuildings`].
            Command::StopBuildings { buildings } => {
                for id in buildings {
                    crate::building_combat::stop(self, *id);
                }
            }
            Command::Attack { units, target } => self.order_attack(units, *target, true),
            Command::AttackPoint { units, point } => self.order_attack_point(units, *point, true),
            // `bsearchenemy` зданиям (N-K112): `TObj(pobj).bsearchenemy :=
            // bState` каждому объекту списка (`unit.script:10545`).
            Command::SearchEnemyBuildings { buildings, on } => {
                for id in buildings {
                    if let Some(b) = self.building_mut(*id) {
                        b.search_enemy = *on;
                    }
                }
            }
            Command::AttackPointBuildings { buildings, point } => {
                self.order_attack_point_buildings(buildings, *point)
            }
            Command::Guard { units, target } => self.order_guard(units, *target, true),
            Command::SearchEnemy { units, on } => {
                // `_unit_ListSetSearchEnemy` (unit.script:10531-10561) и его
                // отрядный вариант (:10563-10611). Флаг НЕЗАВИСИМ от
                // standground: кнопки «Атаковать»/«Не атаковать» стоят рядом
                // с «Держать позицию», а не вместо неё
                // (showunitcontrol.inc:1475, 1492, 1494, 1495).
                let mut squad_ids: Vec<u16> = Vec::new();
                for id in units {
                    if let Some(u) = self.unit_mut(*id) {
                        u.search_enemy = *on;
                        if let Some(s) = u.squad {
                            if !squad_ids.contains(&s) {
                                squad_ids.push(s);
                            }
                        }
                    }
                    // «Не атаковать» снимает и уже выбранную цель: искать
                    // новую юнит не будет, а старая держалась бы вечно.
                    if !*on {
                        if let Some(u) = self.unit_mut(*id) {
                            u.chase = None;
                        }
                    }
                }
                // `TSquad.fSearchVictim` — зеркало флага на весь отряд
                // (unit.script:10587). Отдельным полем его не держим: у нас
                // отрядное чтение сводится к «отряд завёлся» (`aggressive`),
                // а этот флаг снимается вместе с целями.
                if !*on {
                    for s in squad_ids {
                        self.squads[s as usize].aggressive = false;
                    }
                }
            }
            Command::SetStance { units, stance } => {
                // Смена СТОЙКИ (`_unit_OrderGuard`, unit.script:5608-5615;
                // runaway — режим приказа Move). Guard, как и приказы атаки/
                // патруля/охраны, насильно снимает «держать позицию»
                // (player.script:2424); runaway — режим отхода стрелка, его
                // тоже ставит игрок явно. Приказы очереди не трогаем: стойка —
                // отдельный флаг поведения, а не приказ (см. [`Stance`]).
                for id in units {
                    if let Some(u) = self.unit_mut(*id) {
                        u.stance = *stance;
                        if !matches!(stance, Stance::Normal) {
                            u.stand_ground = false;
                        }
                        // Runaway не приобретает и не держит цель — он бежит:
                        // сразу отпускаем текущую (gate bNotRunAway,
                        // u/nothing.inc:262).
                        if matches!(stance, Stance::Runaway) {
                            u.chase = None;
                        }
                    }
                }
            }
            Command::Gate { buildings, open } => {
                for id in buildings {
                    crate::building_combat::set_gate(self, *id, *open);
                }
            }
            Command::FormSquad {
                officer,
                drummer,
                soldiers,
                kind,
            } => self.form_squad(*officer, *drummer, soldiers, *kind),
            Command::AssembleSquad {
                officer,
                soldier,
                formation,
            } => self.assemble_squad(*officer, *soldier, *formation),
            Command::SetSquadFormation { units, kind } => self.set_squad_formation(units, *kind),
            Command::FillSquad { units } => self.fill_squad(units),
            Command::DisbandSquad { units } => self.disband_squad(units),
            Command::StandGround { units, on } => {
                let mut squad_ids: Vec<u16> = Vec::new();
                for id in units {
                    if let Some(u) = self.unit_mut(*id) {
                        u.stand_ground = *on;
                        if let Some(s) = u.squad {
                            if !squad_ids.contains(&s) {
                                squad_ids.push(s);
                            }
                        }
                    }
                }
                for s in squad_ids {
                    let sq = &mut self.squads[s as usize];
                    sq.stand_ground = *on;
                    if !*on {
                        sq.hold = false;
                        sq.hold_progress = 0;
                    }
                }
            }
            Command::Rotate { units, dir } => {
                // Поворот на месте = WriteMove оригинала в свой центр с явным
                // dir (player.script:2485-2503). Нулевой/мусорный dir — игнор.
                let dir = dir.norm();
                if dir == V2::ZERO {
                    return;
                }
                let mut squad_ids: Vec<u16> = Vec::new();
                for id in units {
                    if let Some(s) = self.unit(*id).and_then(|u| u.squad) {
                        if !squad_ids.contains(&s) {
                            squad_ids.push(s);
                        }
                    }
                }
                for s in squad_ids {
                    let s = s as usize;
                    if !self.squads[s].alive {
                        continue;
                    }
                    let Some(center) = self.squad_center(s) else {
                        continue;
                    };
                    let goal = self.map.clamp(center);
                    // Поворот на месте — это остановка отряда (`bCenter =
                    // True`, player.script:582): строй центрируется на текущем
                    // центре, а не отступает за него, как при приказе движения.
                    self.squad_form_up(s, goal, dir, false, MovePlacement::Centered, true);
                }
            }
            Command::Surrender { owner } => crate::victory::surrender(self, *owner),
            Command::BuildWall {
                owner,
                class,
                vertices,
                builders,
            } => crate::wall::build_wall(self, *owner, *class, vertices, builders),
            Command::TransferResources {
                from,
                to,
                res,
                amount,
            } => crate::ally_trade::transfer(self, *from, *to, *res, *amount),
            Command::Repair { units, target } => {
                construction::order_units_to_repair(self, *target, units, true)
            }
        }
    }

    /// Можно ли игроку передавать ресурсы союзнику прямо сейчас — гейт кнопки
    /// «Send resources» (`showmenu.inc:89-95`); ядро проверяет его же перед
    /// исполнением команды. Разбор — [`crate::ally_trade`].
    pub fn ally_trade_allowed(&self, from: u8) -> bool {
        crate::ally_trade::allowed(self, from)
    }
}
