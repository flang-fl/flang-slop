"""Plays plot-tests/clicker.fl (compiled) in the simulator: joining, clicking,
buying, the shop, exact prices against Python integers, and income.

    flang build plot-tests/clicker.fl -o /tmp/clicker.json
    python3 check_clicker_game.py /tmp/clicker.json
"""
import base64
import gzip
import json
import sys

from dfsim import Frame, Sim, parse_blocks


class End(Exception):
    pass


class Game(Sim):
    """One player ("u1"); events run as lines; messages are collected."""

    def __init__(self, path):
        super().__init__(path)
        self.out, self.msg = [], ''
        for t in json.load(open(path)):
            blocks = json.loads(gzip.decompress(base64.b64decode(json.loads(t['template_data'])['code'])))['blocks']
            if blocks[0].get('block') == 'event':
                self.funcs['event:' + blocks[0]['action']] = ([], parse_blocks(blocks[1:]))

    def value(self, fr, item):
        k, d = item['id'], item['data']
        if k == 'g_val' and d['type'] in ('UUID', 'Event Message'):
            return {'UUID': 'u1', 'Event Message': self.msg}[d['type']]
        if k == 'comp':
            return super().value(fr, {'id': 'txt', 'data': d})
        return super().value(fr, item)

    def other(self, fr, b):
        kind, action = b['block'], b.get('action')
        if kind == 'control' and action == 'End':
            raise End
        if kind == 'player_action' and action == 'SendMessage':
            self.out.append(self.value(fr, self.items(b)[0]))
        elif kind in ('select_obj', 'game_action', 'start_process'):
            pass
        else:
            super().other(fr, b)

    def event(self, name, msg=''):
        self.msg, self.out = msg, []
        try:
            self.invoke(Frame(), 'event:' + name, [])
        except End:
            pass
        return self.out


def value(limbs):
    return sum(int(x // 1000) * 1000 ** i for i, x in enumerate(limbs))


def main(path):
    g = Game(path)
    bad = 0

    def check(what, got, want):
        nonlocal bad
        ok = got == want
        bad += not ok
        print('ok   ' if ok else 'WRONG', what, repr(got), '' if ok else f'want {want!r}')

    coins = lambda: value(g.store.get('saved:u1/clicker.coins.limbs'))
    levels = lambda: [x // 1000 for x in g.store.get('saved:u1/clicker.levels')]

    g.event('Join')
    check('join: coins', coins(), 0)
    check('join: levels', levels(), [0] * 7)
    for _ in range(20):
        g.event('RightClick')
    check('20 clicks', coins(), 20)
    check('buy glove', g.event('Chat', '@buy glove'), ['<green>Better Glove is now level 1.'])
    check('coins after buying', coins(), 5)
    check('levels after buying', levels(), [1, 0, 0, 0, 0, 0, 0])
    g.event('RightClick')
    check('a click with the glove earns 2', coins(), 7)
    check('too expensive', g.event('Chat', '@buy miner'), ['<red>Miner costs 100 coins.'])
    check('unknown command', g.event('Chat', '@buy x')[0][:13], '<red>Unknown ')
    check('ordinary chat is left alone', g.event('Chat', 'hello'), [])

    # A saved list from before upgrades were added is padded on join.
    g.store.set('saved:u1/clicker.levels', [1000, 0, 0])
    g.event('Join')
    check('rejoin pads the levels', levels(), [1, 0, 0, 0, 0, 0, 0])
    check('rejoin keeps the coins', coins(), 7)

    shop = g.event('Chat', '@shop')
    check('shop lines', len(shop), 8)
    check('shop header', shop[0], '<gold><b>Shop</b> <gray>(you have 7 coins)')
    check('shop glove', shop[1], '<white>@buy glove</white> <yellow>Better Glove</yellow> lv 1 <gray>+1 per click</gray> <gold>17')
    check('shop portal', shop[7], '<white>@buy portal</white> <yellow>Portal</yellow> lv 0 <gray>+10000/s</gray> <gold>20000000')

    table = [(15, 115), (100, 115), (1100, 115), (5000, 125), (12000, 115), (130000, 115), (20000000, 120)]
    wrong = 0
    for base, growth in table:
        for level in (0, 1, 2, 3, 4, 5, 9, 17, 40, 101):
            got = value(g.call('price', [base * 1000, growth * 1000, level * 1000]))
            want = base * growth ** level // 100 ** level
            if got != want:
                wrong += 1
                print('WRONG price', base, growth, level, got, want)
    check('prices (70, exact)', wrong, 0)

    g.store.set('saved:u1/clicker.levels', [x * 1000 for x in [3, 2, 1, 4, 1, 0, 1]])
    check('per click', g.call('per_click', ['u1']) / 1000, 1 + 3 * 1 + 4 * 25)
    check('per second', g.call('per_second', ['u1']) / 1000, 2 * 1 + 1 * 8 + 1 * 47 + 1 * 10000)
    print('wrong:', bad)
    return bad


if __name__ == '__main__':
    sys.exit(1 if main(sys.argv[1]) else 0)
