"""A small interpreter for compiled flang DiamondFire templates.

Runs function lines with Hypercube's number semantics (DecimalNumber: a Java
long of thousandths; wrapping arithmetic; `x` is a*b/1000 and `/` is a*1000/b,
truncating; 64-bit Bitwise on raw values). Only the blocks the float library
uses are implemented; anything else raises.
"""
import base64, gzip, json, re

M64 = (1 << 64) - 1


def wrap(x):
    x &= M64
    return x - (1 << 64) if x >> 63 else x


def jdiv(a, b):
    q = abs(a) // abs(b)
    return q if (a >= 0) == (b >= 0) else -q


def jrem(a, b):
    return a - jdiv(a, b) * b


def parse_number(s):
    # DecimalNumber.parseNumber
    if '.' in s:
        i = s.index('.')
        ip, dp = s[:i], s[i + 1:][:3]
        dp = dp + '0' * (3 - len(dp)) if dp else '000'
        dv = int(dp)
        iv = 0 if ip in ('', '-') else int(ip)
    else:
        iv, dv = int(s), 0
    v = wrap(iv * 1000)
    v = wrap(v - dv) if s.startswith('-') else wrap(v + dv)
    return v


def num_to_string(v):
    # DecimalNumber.toString
    iv = jdiv(v, 1000)
    dv = abs(jrem(v, 1000))
    if dv:
        s = str(iv)
        if v < 0 and iv == 0:
            s = '-' + s
        return s + '.' + f'{dv:03d}'.rstrip('0')
    return str(iv)


class StopRepeat(Exception):
    pass


class Return(Exception):
    pass


class Frame:
    def __init__(self):
        self.vars = {}
        self.refs = {}

    def resolve(self, name):
        f, n = self, name
        while n in f.refs:
            f, n = f.refs[n]
        return f, n

    def get(self, name):
        f, n = self.resolve(name)
        return f.vars.get(n, 0)

    def set(self, name, value):
        f, n = self.resolve(name)
        f.vars[n] = value


def parse_blocks(blocks):
    """Nest bracketed blocks: [(block, children or None)]."""
    out, stack = [], []
    cur = out
    for b in blocks:
        if b.get('id') == 'bracket':
            if b['direct'] == 'open':
                stack.append(cur)
                kids = []
                cur[-1] = (cur[-1][0], kids)
                cur = kids
            else:
                cur = stack.pop()
        else:
            cur.append((b, None))
    return out


def copy(v):
    """Lists and dictionaries are copied on assignment (deeply)."""
    if isinstance(v, list):
        return [copy(x) for x in v]
    if isinstance(v, dict):
        return {k: copy(x) for k, x in v.items()}
    return v


class Sim:
    def __init__(self, path):
        self.funcs = {}
        for t in json.load(open(path)):
            code = json.loads(gzip.decompress(base64.b64decode(json.loads(t['template_data'])['code'])))
            blocks = code['blocks']
            head = blocks[0]
            if head.get('block') == 'func':
                params = [it['item']['data'] for it in sorted(head['args']['items'], key=lambda i: i['slot'])]
                self.funcs[head['data']] = (params, parse_blocks(blocks[1:]))
        self.steps = 0
        # Game and saved variables, by scope and (interpolated) name.
        self.store = Frame()

    # -- values --
    def items(self, b):
        return [it['item'] for it in sorted(b.get('args', {}).get('items', []), key=lambda i: i['slot'])]

    def value(self, fr, item):
        k, d = item['id'], item['data']
        if k == 'num':
            return parse_number(d['name'])
        if k == 'var':
            f, n = self.ref(fr, item)
            return f.get(n)
        if k == 'g_val' and d['type'] == 'Microseconds Since Startup':
            return self.steps * 100  # a stand-in clock: 0.1 µs per block run
        if k == 'item':
            m = re.search(r'id:"(?:minecraft:)?([^"]+)"', d['item'])
            c = re.search(r'count:(\d+)', d['item'])
            return {'id': m.group(1), 'count': int(c.group(1)) if c else 1}
        if k in ('txt', 'comp'):
            return re.sub(r'%var\(([^)]*)\)', lambda m: self.show(fr.get(m.group(1))), d['name'])
        raise ValueError(f'item {k}')

    def ref(self, fr, item):
        """The frame and name a variable item refers to."""
        d = item['data']
        if d['scope'] == 'line':
            return fr.resolve(d['name'])
        name = re.sub(r'%var\(([^)]*)\)', lambda m: self.show(fr.get(m.group(1))), d['name'])
        return self.store, f"{d['scope']}:{name}"

    def show(self, v):
        return num_to_string(v) if isinstance(v, int) else v

    # -- execution --
    def call(self, name, args):
        """Call a function line; returns the value of its `~r0` return slot (if any)."""
        params, body = self.funcs[name]
        top = Frame()
        items = []
        for i, p in enumerate(params):
            if p['type'] == 'var':
                items.append({'id': 'var', 'data': {'name': f'ret{i}', 'scope': 'line'}})
            else:
                top.vars[f'a{i}'] = args.pop(0)
                items.append({'id': 'var', 'data': {'name': f'a{i}', 'scope': 'line'}})
        self.invoke(top, name, items)
        rets = [top.vars.get(f'ret{i}') for i, p in enumerate(params) if p['type'] == 'var']
        return rets[0] if len(rets) == 1 else tuple(rets)

    def invoke(self, caller, name, items):
        params, body = self.funcs[name]
        fr = Frame()
        for p, it in zip(params, items):
            if p['type'] == 'var':
                assert it['id'] == 'var'
                fr.refs[p['name']] = self.ref(caller, it)
            else:
                fr.vars[p['name']] = copy(self.value(caller, it))
        try:
            self.run(fr, body)
        except Return:
            pass

    def run(self, fr, seq):
        i = 0
        while i < len(seq):
            b, kids = seq[i]
            self.steps += 1
            kind = b['block']
            if kind == 'if_var':
                took = self.cond(fr, b) != (b.get('attribute') == 'NOT')
                if took:
                    self.run(fr, kids)
                if i + 1 < len(seq) and seq[i + 1][0]['block'] == 'else':
                    i += 1
                    if not took:
                        self.steps += 1
                        self.run(fr, seq[i][1])
            elif kind == 'set_var':
                self.set_var(fr, b)
            elif kind == 'repeat':
                self.repeat(fr, b, kids)
            elif kind == 'control':
                if b['action'] == 'StopRepeat':
                    raise StopRepeat
                if b['action'] == 'Return':
                    raise Return
                self.other(fr, b)
            elif kind == 'call_func':
                self.invoke(fr, b['data'], self.items(b))
            else:
                self.other(fr, b)
            i += 1

    def random(self, lo, hi):
        """RandomNumber (whole numbers, in thousandths); subclasses may pick."""
        assert lo == hi, 'only fixed "random" numbers are simulated'
        return lo

    def other(self, fr, b):
        """Blocks the simulator does not model; subclasses may handle them."""
        raise ValueError(b['block'])

    def repeat(self, fr, b, kids):
        a = b['action'].strip()
        it = self.items(b)
        try:
            if a == 'Range':
                var = it[0]['data']['name']
                lo, hi = self.value(fr, it[1]), self.value(fr, it[2])
                v = lo
                while v <= hi:
                    fr.set(var, v)
                    self.run(fr, kids)
                    v += 1000
            elif a == 'ForEach':
                var = it[0]['data']['name']
                for v in copy(self.value(fr, it[1])):
                    fr.set(var, v)
                    self.run(fr, kids)
            elif a == 'Forever':
                for _ in range(100000):
                    self.run(fr, kids)
                else:
                    raise RuntimeError('loop did not stop')
            else:
                raise ValueError(a)
        except StopRepeat:
            pass

    def cond(self, fr, b):
        it = self.items(b)
        a = self.value(fr, it[0])
        rest = [self.value(fr, x) for x in it[1:] if x['id'] != 'bl_tag']
        op = b['action']
        if op == '=':
            return any(a == r for r in rest)
        if op == '!=':
            return all(a != r for r in rest)
        if op == 'InRange':
            return rest[0] <= a <= rest[1]
        if op == 'ListContains':
            return any(r in a for r in rest)
        if op == 'DictHasKey':
            return rest[0] in a
        if op == 'VarIsType':
            want = next(x['data']['option'] for x in it if x['id'] == 'bl_tag' and x['data']['tag'] == 'Variable Type')
            kind = {int: 'Number', str: 'String', list: 'List'}.get(type(a), 'Dictionary' if isinstance(a, dict) and 'id' not in a else 'Item')
            return kind == want
        if op == 'StartsWith':
            return any(a.startswith(r) for r in rest)
        if op == 'EndsWith':
            return any(a.endswith(r) for r in rest)
        if op == 'Contains':
            return any(r in a for r in rest)
        r = rest[0]
        return {'<': a < r, '<=': a <= r, '>': a > r, '>=': a >= r}[op]

    def set_var(self, fr, b):
        a = b['action'].strip()
        it = self.items(b)
        tags = {x['data']['tag']: x['data']['option'] for x in it if x['id'] == 'bl_tag'}
        it = [x for x in it if x['id'] != 'bl_tag']
        F, N = self.ref(fr, it[0])
        vals = [self.value(fr, x) for x in it[1:]]
        if a == '=':
            r = copy(vals[0])
        elif a == 'CreateList':
            r = copy(list(vals))
        elif a == 'AppendValue':
            r = F.get(N) + copy(vals)
        elif a == 'InsertListValue':
            l, i = list(F.get(N)), jdiv(vals[0], 1000)
            assert 1 <= i <= len(l) + 1, ('InsertListValue out of range', i, len(l))
            l.insert(i - 1, copy(vals[1]))
            r = l
        elif a == 'PopListValue':
            SF, SN = self.ref(fr, it[1])
            l = list(SF.get(SN))
            i = jdiv(vals[1], 1000) if len(vals) > 1 else len(l)
            r = l.pop(i - 1) if 1 <= i <= len(l) else 0
            SF.set(SN, l)
        elif a == 'GetValueIndex':
            l = vals[0]
            r = (l.index(vals[1]) + 1) * 1000 if vals[1] in l else 0
        elif a == 'CreateDict':
            r = {}
        elif a == 'SetDictValue':
            r = dict(F.get(N))
            r[vals[0]] = copy(vals[1])
        elif a == 'GetDictValue':
            r = copy(vals[0].get(vals[1], 0))
        elif a == 'GetDictSize':
            r = len(vals[0]) * 1000
        elif a == 'GetDictKeys':
            r = list(vals[0].keys())
        elif a == 'GetDictValues':
            r = copy(list(vals[0].values()))
        elif a == 'RemoveDictEntry':
            r = dict(F.get(N))
            r.pop(vals[0], None)
        elif a == 'ClearDict':
            r = {}
        elif a == 'GetListValue':
            l, i = vals[0], jdiv(vals[1], 1000)
            r = l[i - 1] if 1 <= i <= len(l) else 0
        elif a == 'SetListValue':
            l, i = list(F.get(N)), jdiv(vals[0], 1000)
            assert 1 <= i <= len(l), ('SetListValue out of range', i, len(l))
            l[i - 1] = vals[1]
            r = l
        elif a == 'ListLength':
            r = len(vals[0]) * 1000
        elif a == 'RemoveListIndex':
            l = list(F.get(N))
            for v in sorted((jdiv(v, 1000) for v in vals), reverse=True):
                del l[v - 1]
            r = l
        elif a == '+':
            r = vals[0]
            for v in vals[1:]:
                r = wrap(r + v)
        elif a == '-':
            r = vals[0]
            for v in vals[1:]:
                r = wrap(r - v)
        elif a == 'x':
            r = vals[0]
            for v in vals[1:]:
                r = jdiv(wrap(r * v), 1000)
        elif a == '/':
            r = vals[0]
            for v in vals[1:]:
                if v == 0:
                    r = 0
                    break
                r = wrap(jdiv(wrap(r * 1000), v))
            if tags.get('Division Mode') == 'Floor result':
                r = jdiv(r, 1000) * 1000
        elif a == '+=':
            r = wrap(F.get(N) + sum(vals))
        elif a == '-=':
            r = wrap(F.get(N) - sum(vals))
        elif a == '%':
            r = 0 if vals[1] == 0 else jrem(vals[0], vals[1])
        elif a == 'RandomNumber':
            r = self.random(vals[0], vals[1])
        elif a == 'Root':
            import math
            r = wrap(int(math.pow(vals[0] / 1000, 1000 / vals[1]) * 1000))
        elif a == 'SplitString':
            sep = vals[1] if len(vals) > 1 else ' '
            r = vals[0].split(sep)
        elif a == 'Exponent':
            import math
            r = wrap(int(math.pow(vals[0] / 1000, vals[1] / 1000) * 1000))
        elif a == 'Logarithm':
            import math
            x, base = vals[0] / 1000, (vals[1] / 1000 if len(vals) > 1 else math.e)
            r = 0 if x <= 0 or base <= 0 or base == 1 else wrap(int(math.log(x) / math.log(base) * 1000))
        elif a == 'MaxNumber':
            r = max(vals)
        elif a == 'MinNumber':
            r = min(vals)
        elif a == 'ClampNumber':
            r = min(max(vals[0], vals[1]), vals[2])
        elif a == 'AbsoluteValue':
            r = wrap(abs(vals[0]))
        elif a == 'RoundNumber':
            mult = vals[1] if len(vals) > 1 else 1000
            v = vals[0]
            mode = tags['Round Mode']
            def floor_(v):
                q = jdiv(v, mult) * mult
                return q - mult if v < 0 and q != v else q
            def ceil_(v):
                return floor_(v) + mult if jrem(v, mult) != 0 else v
            if mode == 'Floor':
                r = floor_(v)
            elif mode == 'Ceiling':
                r = ceil_(v)
            else:
                down = (abs(v) % mult < mult // 2) ^ (v < 0)
                r = floor_(v) if down else ceil_(v)
        elif a == 'Bitwise':
            assert tags.get('Bit Precision') == '64-bit', tags
            x, y, op = vals[0], vals[1], tags['Operator']
            if op == '&':
                r = x & y
            elif op == '|':
                r = x | y
            elif op == '^':
                r = x ^ y
            elif op == '<<':
                r = wrap(x << (y & 63))
            elif op == '>>':
                r = x >> (y & 63)
            elif op == '>>>':
                r = wrap((x & M64) >> (y & 63))
            else:
                raise ValueError(op)
        # Items are dicts: id, name, lore (a list of lines), count, glowing.
        elif a == 'SetItemName':
            r = dict(copy(vals[0]), name=vals[1])
        elif a == 'AddItemLore':
            r = copy(vals[0])
            r['lore'] = r.get('lore', []) + list(vals[1:])
        elif a == 'SetItemAmount':
            r = dict(copy(vals[0]), count=vals[1] // 1000)
        elif a == 'SetItemGlowing':
            r = dict(copy(vals[0]), glowing=tags.get('Glowing', 'Enable') == 'Enable')
        elif a == 'SetItemTag':
            r = copy(vals[0])
            r['tags'] = dict(r.get('tags', {}), **{vals[1]: vals[2]})
        elif a == 'GetItemTag':
            r = (vals[0] or {}).get('tags', {}).get(vals[1], 0)
        elif a == 'HiddenComponents':
            # Which tooltip components are hidden; the name always shows.
            mode, named = tags.get('Hiding Mode', 'Hide all'), set(v.split(':')[-1] for v in vals[1:])
            r = copy(vals[0])
            r['shown_lore'] = {'Hide all': False, 'Show all': True, 'Hide all except': 'lore' in named,
                               'Show all except': 'lore' not in named, 'Hide': 'lore' not in named,
                               'Show': True}[mode]
        else:
            raise ValueError(a)
        F.set(N, r)
