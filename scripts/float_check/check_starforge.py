"""Plays plot-tests/starforge.fl (compiled) in the simulator, through its
menus (a click finds its button by the clicked item's tags): striking and heat, the shops, crits, falling stars, both resets, and
save compatibility with a rebuilt game that has new upgrades.

    flang build plot-tests/starforge.fl -o /tmp/sf.json
    flang build <starforge with a new upgrade> -o /tmp/sf2.json     (optional)
    python3 check_starforge.py /tmp/sf.json [/tmp/sf2.json]
"""
import base64
import gzip
import json
import math
import sys

from dfsim import Frame, Sim, parse_blocks


class End(Exception):
    pass


class Game(Sim):
    """One player ("u1"). Events run as lines; chat messages, titles and the
    open menu are recorded. `self.luck` picks random numbers: 'low' (crits and
    stars happen) or 'high'."""

    def __init__(self, path, store=None):
        super().__init__(path)
        if store is not None:
            self.store = store
        self.out, self.luck = [], 'high'
        self.event_values = {}
        self.menu, self.title, self.rows = None, None, 0
        for t in json.load(open(path)):
            blocks = json.loads(gzip.decompress(base64.b64decode(json.loads(t['template_data'])['code'])))['blocks']
            if blocks[0].get('block') == 'event':
                self.funcs['event:' + blocks[0]['action']] = ([], parse_blocks(blocks[1:]))

    def random(self, lo, hi):
        return lo if self.luck == 'low' else hi

    def value(self, fr, item):
        k, d = item['id'], item['data']
        if k == 'g_val':
            if d['type'] == 'UUID':
                return 'u1'
            return self.event_values[d['type']]
        if k == 'snd':
            return 'sound:' + d['sound']
        return super().value(fr, item)

    def other(self, fr, b):
        kind, action = b['block'], (b.get('action') or '').strip()
        if kind == 'control' and action == 'End':
            raise End
        if kind in ('select_obj', 'game_action', 'start_process'):
            return
        if kind != 'player_action':
            return super().other(fr, b)
        args = [self.value(fr, x) for x in self.items(b) if x['id'] != 'bl_tag']
        if action == 'ShowInv':
            self.menu, self.rows = {}, 3
        elif action == 'ExpandInv':
            self.rows = 6
        elif action == 'SetInvName':
            self.title = args[0]
        elif action == 'SetMenuItem':
            if self.menu is not None and args[0] // 1000 <= self.rows * 9:
                self.menu[args[0] // 1000 - 1] = args[1]
        elif action == 'CloseInv':
            self.menu = None
        else:
            self.out.append((action, args))

    def event(self, name, **values):
        self.event_values, self.out = values, []
        try:
            self.invoke(Frame(), 'event:' + name, [])
        except End:
            pass
        return self.out

    def said(self):
        return [v[0] for a, v in self.out if a == 'SendMessage']

    def titles(self):
        return [v for a, v in self.out if a == 'SendTitle']

    def sounds(self):
        return [v[0] for a, v in self.out if a == 'PlaySound']

    def press_f(self):
        return self.event('SwapHands')

    def click(self, slot, right=False):
        assert self.menu is not None, 'no menu is open'
        return self.event('ClickMenuSlot', **{'Event Clicked Slot Index': (slot + 1) * 1000,
                                              'Event Clicked Slot Item': self.menu.get(slot, {'id': 'air'}),
                                              'Inventory Event Click Type': 'right' if right else 'left'})

    def name(self, slot):
        return self.menu.get(slot, {}).get('name')

    def lore(self, slot):
        """The lore a player sees: none if the item hides it."""
        item = self.menu.get(slot, {})
        return item.get('lore', []) if item.get('shown_lore', True) else []

    # -- saved values --
    def num(self, name, scope='saved'):
        return self.store.get(f'{scope}:u1/{name}') / 1000

    def big(self, name, scope='saved'):
        m, e = self.num(name + '.m', scope), self.num(name + '.e', scope)
        return 0.0 if m == 0 else m * 10 ** (e - 5)

    def set_big(self, name, x):
        e = math.floor(math.log10(x))
        self.store.set(f'saved:u1/{name}.m', round(x / 10 ** (e - 5)) * 1000)
        self.store.set(f'saved:u1/{name}.e', e * 1000)

    def levels(self):
        return {k: v // 1000 for k, v in self.store.get('saved:u1/sf.levels').items()}


def close(a, b):
    return abs(a - b) <= 1e-5 * max(abs(a), abs(b), 1)


# Menu slots (see starforge.fl).
FORGE, TEMPER, RUNES, STATS, QUENCH, HELP, REFORGE = 10, 12, 14, 16, 20, 22, 24
BACK, YES, NO = 49, 11, 15


def shop_slot(i):
    return 10 + i // 7 * 9 + i % 7


def main(path, path2=None):
    g = Game(path)
    bad = 0

    def check(what, got, want, ok=None):
        nonlocal bad
        ok = (got == want) if ok is None else ok
        bad += not ok
        print('ok   ' if ok else 'WRONG', what, repr(got), '' if ok else f'want {want!r}')

    g.event('Join')
    check('new save: version', g.num('sf.version'), 1)
    check('new save: sparks', g.big('sf.sparks'), 0.0)

    # Heat: +2 per strike, x(1 + heat/50). With no time passing (no cooling),
    # the 50th strike reaches 100 (white-hot, x5).
    for _ in range(49):
        g.event('RightClick')
    want = sum(1 + 2 * k / 50 for k in range(1, 50))
    check('49 strikes with rising heat', g.big('sf.sparks'), want, close(g.big('sf.sparks'), want))
    g.event('RightClick')
    check('50th strike turns white-hot', g.titles()[0][0][:20], '<#ffffff><b>WHITE-HO')
    check('white-hot strike is x5', g.big('sf.sparks'), want + 5, close(g.big('sf.sparks'), want + 5))
    g.event('RightClick')
    check('still white-hot', g.big('sf.sparks'), want + 10, close(g.big('sf.sparks'), want + 10))
    have = int(want + 10)

    # The main menu.
    g.press_f()
    check('F opens the main menu', (g.title, g.rows), ('<gold><b>Starforge', 3))
    check('status item', g.name(4), f'<gold>{have} sparks')
    check('forge button', g.name(FORGE), '<gold><b>Forge')
    check('temper is locked', g.name(TEMPER), '<dark_gray>Temper')
    check('quench shows the goal', g.lore(QUENCH)[2], f'<gray>This run: <white>{have}')
    check('help', g.lore(HELP)[0], '<gray>Right-click to strike the anvil.')
    check('buttons carry their action', (g.menu[FORGE]['tags'], g.menu[TEMPER].get('tags')), ({'sf.do': 'forge'}, None))
    g.click(TEMPER)
    check('a locked button does nothing', g.title, '<gold><b>Starforge')

    # The forge shop.
    g.click(FORGE)
    check('forge shop', (g.title, g.rows), ('<gold><b>Forge', 6))
    check('wallet', g.name(4), f'<gold>{have} sparks')
    check('affordable upgrade', (g.menu[shop_slot(0)]['id'], g.name(shop_slot(0)), g.menu[shop_slot(0)].get('glowing')), ('mace', '<yellow>Heavier Hammer <gray>lv 0', True))
    check('upgrade lore', g.lore(shop_slot(0)), [
        '<dark_gray><i>A heavier head throws more sparks.', '',
        '<gray>Now: <dark_gray>nothing yet', '<gray>Next level: <aqua>+1 sparks per strike', '',
        '<gray>Cost: <green>15 sparks', '<yellow>Left-click: buy 1 <dark_gray>| <yellow>Right-click: buy max'])
    check('limited upgrade', g.name(shop_slot(1)), '<yellow>Bellows <gray>lv 0/10')
    check('too expensive upgrade', (g.name(shop_slot(7)), g.menu[shop_slot(7)].get('glowing')), ('<red>Star Anvil <gray>lv 0', None))
    check('too expensive lore', g.lore(shop_slot(7))[3:], ['<gray>Next level: <aqua>x2 sparks', '', f'<gray>Cost: <red>1e6 sparks <dark_gray>(you have {have})', '<dark_gray>Earn more sparks to buy this'])
    check('back button', g.name(BACK), '<white>Back')
    check('shop items carry their upgrade id', g.menu[shop_slot(2)]['tags'], {'sf.do': 'buy', 'sf.upgrade': 'whetstone'})

    g.click(shop_slot(0))
    check('left-click buys one', g.levels(), {'hammer': 1})
    left = want + 10 - 15
    check('sparks after buying', g.big('sf.sparks'), left, close(g.big('sf.sparks'), left))
    check('the shop is redrawn', (g.name(shop_slot(0)), g.menu[shop_slot(0)]['count'], g.lore(shop_slot(0))[2:4], g.name(4)),
          ('<yellow>Heavier Hammer <gray>lv 1', 1, ['<gray>Now: <white>+1 sparks per strike', '<gray>Next level: <aqua>+2 sparks per strike'], f'<gold>{int(left)} sparks'))
    g.click(shop_slot(0), right=True)
    hammer = 1
    while 15 * 1.18 ** hammer <= left:
        left -= 15 * 1.18 ** hammer
        hammer += 1
    check('right-click buys as many as it can', g.levels(), {'hammer': hammer})
    want = left
    # (Each price is rounded to DF's three decimals.)
    check('sparks after buying many', g.big('sf.sparks'), want, abs(g.big('sf.sparks') - want) < 0.01)
    g.click(shop_slot(7))
    check('too expensive', g.said()[0], '<red>Star Anvil costs ...; you have ...', g.said()[0].startswith('<red>Star Anvil costs '))
    check('a refusing sound', g.sounds(), ['sound:minecraft:entity.villager.no'])
    g.click(40)
    check('an empty slot does nothing', (g.levels(), g.out), ({'hammer': hammer}, []))
    # Effect texts for other effects, and a fully upgraded item.
    lv = g.store.get('saved:u1/sf.levels')
    lv.update({'anvil': 3000, 'tongs': 5000})
    g.click(BACK)
    g.click(FORGE)
    check('a multiplier', g.lore(shop_slot(7))[2:4], ['<gray>Now: <white>x8 sparks', '<gray>Next level: <aqua>x16 sparks'])
    check('fully upgraded', (g.name(shop_slot(3)), g.lore(shop_slot(3))[2:]),
          ('<green>Insulated Tongs <gray>lv 5/5', ['<gray>Now: <white>heat fades 10% less per second', '<gray>Next: <dark_gray>highest level reached', '', '<green>Fully upgraded', '']))
    g.click(shop_slot(3))
    check('a fully upgraded item cannot be bought', g.levels()['tongs'], 5)
    # (Set in the save directly, so the cached stats never saw them.)
    del lv['anvil'], lv['tongs']
    g.press_f()
    check('back to the main menu', g.title, '<gold><b>Starforge')

    # Crit (x2) while white-hot (x5) with base 1 + hammer, then a falling star.
    base = 1 + hammer
    before = g.big('sf.sparks')
    g.luck = 'low'
    g.event('RightClick')
    g.luck = 'high'
    check('crit while white-hot', g.big('sf.sparks') - before, base * 10.0, close(g.big('sf.sparks') - before, base * 10.0))
    check('a star falls', g.titles()[-1][0], '<yellow>A star is falling!')
    before = g.big('sf.sparks')
    g.event('Sneak')
    check('catching it gives 200 x base', g.big('sf.sparks') - before, base * 200.0, close(g.big('sf.sparks') - before, base * 200.0))
    check('caught title', g.titles()[0][1], f'<gold>+{base * 200} sparks')
    g.event('Sneak')
    check('only once', g.titles(), [])

    # Quench through the menu, with a confirmation.
    g.press_f()
    g.click(QUENCH)
    check('quench needs a full run', g.title, '<gold><b>Starforge')
    g.set_big('sf.run_sparks', 4.2 * 2e8)
    g.press_f()
    check('quench ready', (g.name(QUENCH), g.lore(QUENCH)[0]), ('<aqua><b>Quench', '<gray>Gain <white>2 temper</white>.'))
    g.click(QUENCH)
    check('asks first', g.title, '<aqua><b>Quench?')
    g.click(NO)
    check('no goes back', (g.title, g.big('sf.temper')), ('<gold><b>Starforge', 0.0))
    g.click(QUENCH)
    g.click(YES)
    check('quenched', (g.big('sf.temper'), g.levels(), g.big('sf.sparks'), g.menu), (2.0, {}, 0.0, None))
    check('unspent temper: +2% each', g.big('sf.stats.mult', 'unsaved'), 1.04, close(g.big('sf.stats.mult', 'unsaved'), 1.04))

    g.press_f()
    check('temper open', g.name(TEMPER), '<aqua><b>Temper')
    g.click(TEMPER)
    check('temper shop', (g.title, g.name(4)), ('<aqua><b>Temper', '<aqua>2 temper'))
    g.click(shop_slot(0))
    check('bought with temper', (g.levels(), g.big('sf.temper')), ({'edge': 1}, 1.0))
    check('edge x2', g.big('sf.stats.mult', 'unsaved'), 2.04, close(g.big('sf.stats.mult', 'unsaved'), 2.04))
    g.click(BACK)
    g.click(RUNES)
    check('runes locked', g.title, '<gold><b>Starforge')

    # Reforge.
    # One starmetal per 40 temper.
    g.set_big('sf.run_temper', 119)
    g.press_f()
    check('reforge ready', g.lore(REFORGE)[0], '<gray>Gain <white>2 starmetal</white>.')
    g.click(REFORGE)
    g.click(YES)
    check('reforged', (g.big('sf.starmetal'), g.big('sf.temper'), g.levels()), (2.0, 0.0, {}))
    check('starmetal: +100% each', g.big('sf.stats.mult', 'unsaved'), 3.0, close(g.big('sf.stats.mult', 'unsaved'), 3.0))
    g.press_f()
    g.click(RUNES)
    check('rune shop', (g.title, g.name(shop_slot(4))), ('<light_purple><b>Runes', '<red>Starmetal Hammer <gray>lv 0'))
    g.click(shop_slot(0))
    check('bought a rune', g.levels(), {'echo': 1})
    check('rune lore', g.lore(shop_slot(0))[2:4], ['<gray>Now: <white>15% of strikes count twice', '<gray>Next level: <aqua>30% of strikes count twice'])
    check('a one-level rune', (g.name(shop_slot(1)), g.lore(shop_slot(1))[3]), ('<red>Rune of Embers <gray>lv 0/1', '<gray>Next level: <aqua>white-hot cools to 60 heat'))
    g.click(BACK)
    check('records', g.lore(STATS), ['<gray>Strikes: <white>52', '<gray>Stars caught: <white>1', '<gray>Quenches: <white>1', '<gray>Reforges: <white>1'])

    if path2:
        # The same save, played with a rebuilt game that has a new upgrade
        # (`chisel`, second in the forge) and a new saved value.
        g.store.get('saved:u1/sf.levels')['hammer'] = 3000
        g2 = Game(path2, g.store)
        g2.event('Join')
        check('rebuilt: levels kept', g2.levels(), {'echo': 1, 'hammer': 3})
        check('rebuilt: new saved value migrated', (g2.num('sf.best_heat'), g2.num('sf.version')), (0, 2))
        g2.press_f()
        g2.click(FORGE)
        check('rebuilt: new upgrade at level 0', (g2.name(shop_slot(1)), g2.lore(shop_slot(1))[3]), ('<red>Chisel <gray>lv 0', '<gray>Next level: <aqua>+0.05x crit power'))
        check('rebuilt: old upgrade keeps its level', (g2.name(shop_slot(0)), g2.lore(shop_slot(0))[2]), ('<red>Heavier Hammer <gray>lv 3', '<gray>Now: <white>+3 sparks per strike'))
        check('rebuilt: later upgrades move along', g2.name(shop_slot(8)), '<red>Star Anvil <gray>lv 0')
    print('wrong:', bad)
    return bad


if __name__ == '__main__':
    sys.exit(1 if main(*sys.argv[1:]) else 0)
