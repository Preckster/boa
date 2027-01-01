#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Writes the hash of the trial as WebAssembly, step by step as the script has it, in two forms.

Usage: hot_wasm.py OUT_DIR

`typed.wasm`: every number is an i32 in a local, as a compiler may write it that has proved that only the low 32 bits
of each number count. `checked.wasm`: every value stays in the form of the engine in a register in memory, and each
step looks at the kind of its operands and has a slow way for doubles: what a compiler without types can write.

The hash follows js-sha256 (https://github.com/emn178/js-sha256), which has this licence:

Copyright (c) 2014-2026 Chen, Yi-Cyuan

MIT License

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE
LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION
WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

The functions are written below in Python's syntax and never run as Python: `>>` is the script's `>>>`.
"""

import ast
import struct
import sys
from pathlib import Path

I32, I64, F64 = 0x7F, 0x7E, 0x7C
TAG = 0x7FF90000
Q, K, K_DOUBLES, H, S, H_BOXED, S_BOXED, C, SLOTS, TEXT = 0, 512, 1024, 1536, 1600, 1664, 1728, 1920, 2048, 65536
STATE = {"BLOCK": 0, "START": 1, "BYTES": 2, "HASHED": 3, "LAST": 4}

ROUND = """
    t = ({o} >> 2 | {o} << 30) ^ ({o} >> 13 | {o} << 19) ^ ({o} >> 22 | {o} << 10)
    c = ({keep} := {o} & {M}) ^ {o} & {z} ^ {kept}
    {a} = {e} + (i := {a} + (r := ({A} >> 6 | {A} << 26) ^ ({A} >> 11 | {A} << 21) ^ ({A} >> 25 | {A} << 7)) + ({A} & {f} ^ ~{A} & {L}) + K[n + {k}] + Q[n + {k}]) << 0
    {e} = i + (t + c) << 0
"""
# Each round has the names of the one before, turned by one place.
NAMES = ["o", "M", "z", "e", "A", "f", "L", "a"]
ROUNDS = ""
for number in range(4):
    o, M, z, e, A, f, L, a = (NAMES[(j - number) % 4] for j in range(4)), 0, 0, 0, 0, 0, 0, 0
    first = [NAMES[(j - number) % 4] for j in range(4)]
    second = [NAMES[4 + (j - number) % 4] for j in range(4)]
    ROUNDS += ROUND.format(
        o=first[0], M=first[1], z=first[2], e=first[3], A=second[0], f=second[1], L=second[2], a=second[3],
        keep="wsGD"[number], kept="DwsG"[number], k=number,
    )

BLOCK = """
o = H[0]; M = H[1]; z = H[2]; e = H[3]; A = H[4]; f = H[5]; L = H[6]; a = H[7]
n = 16
while n < 64:
    t = ((i := Q[n - 15]) >> 7 | i << 25) ^ (i >> 18 | i << 14) ^ i >> 3
    r = ((i := Q[n - 2]) >> 17 | i << 15) ^ (i >> 19 | i << 13) ^ i >> 10
    Q[n] = Q[n - 16] + t + Q[n - 7] + r << 0
    n += 1
D = M & z
n = 0
while n < 64:
""" + ROUNDS + """
    n += 4
H[0] = H[0] + o << 0; H[1] = H[1] + M << 0; H[2] = H[2] + z << 0; H[3] = H[3] + e << 0
H[4] = H[4] + A << 0; H[5] = H[5] + f << 0; H[6] = H[6] + L << 0; H[7] = H[7] + a << 0
"""

UPDATE = """
u = 0
while u < length:
    if S[HASHED]:
        S[HASHED] = 0
        Q[0] = S[BLOCK]
        """ + "; ".join(f"Q[{j}] = 0" for j in range(1, 17)) + """
    r = S[START]
    while u < length and r < 64:
        t = T[u]
        if t < 128:
            Q[r >> 2] |= t << C[3 & r]; r += 1
        elif t < 2048:
            Q[r >> 2] |= (192 | t >> 6) << C[3 & r]; r += 1
            Q[r >> 2] |= (128 | 63 & t) << C[3 & r]; r += 1
        elif t < 55296 or t >= 57344:
            Q[r >> 2] |= (224 | t >> 12) << C[3 & r]; r += 1
            Q[r >> 2] |= (128 | t >> 6 & 63) << C[3 & r]; r += 1
            Q[r >> 2] |= (128 | 63 & t) << C[3 & r]; r += 1
        else:
            u += 1
            t = 65536 + ((1023 & t) << 10 | 1023 & T[u])
            Q[r >> 2] |= (240 | t >> 18) << C[3 & r]; r += 1
            Q[r >> 2] |= (128 | t >> 12 & 63) << C[3 & r]; r += 1
            Q[r >> 2] |= (128 | t >> 6 & 63) << C[3 & r]; r += 1
            Q[r >> 2] |= (128 | 63 & t) << C[3 & r]; r += 1
        u += 1
    S[LAST] = r
    S[BYTES] = S[BYTES] + (r - S[START])
    if r >= 64:
        S[BLOCK] = Q[16]
        S[START] = r - 64
        block()
        S[HASHED] = 1
    else:
        S[START] = r
"""

OUT = """
n = 0
while n < length:
    t = T[n]
    n += 1
"""


def unsigned(value: int) -> bytes:
    out = bytearray()
    while True:
        byte, value = value & 127, value >> 7
        out.append(byte | (128 if value else 0))
        if not value:
            return bytes(out)


def signed(value: int) -> bytes:
    out = bytearray()
    while True:
        byte, value = value & 127, value >> 7
        done = (value == 0 and not byte & 64) or (value == -1 and byte & 64)
        out.append(byte | (0 if done else 128))
        if done:
            return bytes(out)


def const(value: int) -> bytes:
    return b"\x41" + signed(value - (1 << 32) if value >= 1 << 31 else value)


def long(value: int) -> bytes:
    return b"\x42" + signed(value)


def get(local: int) -> bytes:
    return b"\x20" + unsigned(local)


def put(local: int) -> bytes:
    return b"\x21" + unsigned(local)


def tee(local: int) -> bytes:
    return b"\x22" + unsigned(local)


def load(kind: str, offset: int) -> bytes:
    code, align = {"i32": (0x28, 2), "i64": (0x29, 3), "f64": (0x2B, 3), "u16": (0x2F, 1)}[kind]
    return bytes([code, align]) + unsigned(offset)


def store(kind: str, offset: int) -> bytes:
    code, align = {"i32": (0x36, 2), "i64": (0x37, 3)}[kind]
    return bytes([code, align]) + unsigned(offset)


def either(condition: bytes, yes: bytes, no: bytes, kind: int = 0x40) -> bytes:
    return condition + bytes([0x04, kind]) + yes + (b"\x05" + no if no else b"") + b"\x0b"


def loop(condition: bytes, body: bytes) -> bytes:
    return b"\x02\x40\x03\x40" + condition + b"\x45\x0d\x01" + body + b"\x0c\x00\x0b\x0b"


CALL = b"\x10"
AND, OR, XOR, ADD, SUB, SHL, USHR, EQ, LESS, MORE_EQUAL = (bytes([b]) for b in (0x71, 0x72, 0x73, 0x6A, 0x6B, 0x74, 0x76, 0x46, 0x48, 0x4E))
WRAP, TRUE_SIGNED, TRUE_UNSIGNED, LONG_OR, LONG_USHR, LONG_ADD, LONG_SUB, LONG_EQ = (bytes([b]) for b in (0xA7, 0xAC, 0xAD, 0x84, 0x88, 0x7C, 0x7D, 0x51))
REINTERPRET, DOUBLE_OF_LONG, LONG_OF_DOUBLE, DOUBLE_OF_INT = b"\xbd", b"\xb9", b"\xbf", b"\xb7"
OPERATORS = {ast.BitAnd: AND, ast.BitOr: OR, ast.BitXor: XOR, ast.Add: ADD, ast.Sub: SUB, ast.LShift: SHL, ast.RShift: USHR}
# The functions of the module: the two imports come first.
CHAR, ONE, TO_INT, TO_DOUBLE, SLOW_ADD, SLOW_SUB, SLOW_LESS, BLOCK_AT, UPDATE_AT, UPDATE_OUT_AT, NOTHING_AT, OUT_AT = range(12)


def fixed(node: ast.expr) -> int | None:
    if isinstance(node, ast.Constant):
        return node.value
    if isinstance(node, ast.Name) and node.id in STATE:
        return STATE[node.id]
    return None


class Typed:
    """Every variable is an i32 in a local."""

    def __init__(self, parameters: list[str], text_by_call: bool) -> None:
        self.names = {name: i for i, name in enumerate(parameters)}
        self.parameters, self.text_by_call = len(parameters), text_by_call

    def local(self, name: str) -> int:
        return self.names.setdefault(name, len(self.names))

    def place(self, node: ast.Subscript) -> tuple[bytes, str, int]:
        name = node.value.id
        kind = "u16" if name == "T" else "i32"
        base = {"Q": Q, "K": K, "H": H, "S": S, "C": C, "T": TEXT}[name]
        index = fixed(node.slice)
        if index is not None:
            return const(0), kind, base + 4 * index
        size = b"\x41\x01\x74" if kind == "u16" else b"\x41\x02\x74"
        return self.value(node.slice) + size, kind, base

    def value(self, node: ast.expr) -> bytes:
        number = fixed(node)
        if number is not None:
            return const(number)
        match node:
            case ast.Name():
                return get(self.local(node.id))
            case ast.NamedExpr():
                return self.value(node.value) + tee(self.local(node.target.id))
            case ast.UnaryOp(op=ast.Invert()):
                return self.value(node.operand) + const(-1) + XOR
            case ast.Subscript(value=ast.Name(id="T")) if self.text_by_call:
                return self.value(node.slice) + CALL + unsigned(CHAR)
            case ast.Subscript():
                address, kind, base = self.place(node)
                return address + load(kind, base)
            case ast.BinOp():
                if isinstance(node.op, ast.LShift) and fixed(node.right) == 0:
                    return self.value(node.left)
                return self.value(node.left) + self.value(node.right) + OPERATORS[type(node.op)]
        raise NotImplementedError(ast.dump(node))

    def test(self, node: ast.expr) -> bytes:
        match node:
            case ast.Compare():
                operator = {ast.Lt: LESS, ast.GtE: MORE_EQUAL}[type(node.ops[0])]
                return self.value(node.left) + self.value(node.comparators[0]) + operator
            case ast.BoolOp():
                left, right = (self.test(part) for part in node.values)
                if isinstance(node.op, ast.And):
                    return either(left, right, const(0), I32)
                return either(left, const(1), right, I32)
        return self.value(node)

    def assign(self, target: ast.expr, value: ast.expr) -> bytes:
        if isinstance(target, ast.Name):
            return self.value(value) + put(self.local(target.id))
        address, kind, base = self.place(target)
        return address + self.value(value) + store(kind, base)

    def merge(self, target: ast.Subscript, operator: ast.operator, value: ast.expr) -> bytes:
        address, kind, base = self.place(target)
        at = self.local("$at")
        return address + tee(at) + get(at) + load(kind, base) + self.value(value) + OPERATORS[type(operator)] + store(kind, base)

    def body(self, lines: list[ast.stmt]) -> bytes:
        out = b""
        for line in lines:
            match line:
                case ast.Assign():
                    out += self.assign(line.targets[0], line.value)
                case ast.AugAssign(target=ast.Name()):
                    out += self.assign(line.target, ast.BinOp(line.target, line.op, line.value))
                case ast.AugAssign():
                    out += self.merge(line.target, line.op, line.value)
                case ast.While():
                    out += loop(self.test(line.test), self.body(line.body))
                case ast.If():
                    out += either(self.test(line.test), self.body(line.body), self.body(line.orelse))
                case ast.Expr(value=ast.Call()):
                    out += CALL + unsigned(BLOCK_AT)
                case _:
                    raise NotImplementedError(ast.dump(line))
        return out

    def function(self, source: str) -> bytes:
        code = self.start() + self.body(ast.parse(source).body) + b"\x0b"
        return self.locals() + code

    def start(self) -> bytes:
        return b""

    def locals(self) -> bytes:
        count = len(self.names) - self.parameters
        return b"\x01" + unsigned(count) + bytes([I32]) if count else b"\x00"


class Checked(Typed):
    """Every variable and every result in between is a value of the engine in a register in memory."""

    def __init__(self, parameters: list[str], text_by_call: bool, slots: int) -> None:
        super().__init__(parameters, text_by_call)
        self.slots, self.base, self.depth = {}, slots, 0
        # Two longs for the operands, one for a sum, and an i32.
        self.x, self.y, self.sum, self.at = (len(parameters) + i for i in range(4))

    def locals(self) -> bytes:
        return b"\x02\x03" + bytes([I64]) + b"\x01" + bytes([I32])

    def start(self) -> bytes:
        return b"".join(self.keep(self.slot(name), self.box(get(i))) for name, i in self.names.items())

    def slot(self, name: str) -> int:
        return self.base + 8 * self.slots.setdefault(name, len(self.slots))

    def between(self) -> int:
        self.depth += 1
        return self.slot(f"${self.depth}")

    @staticmethod
    def box(number: bytes) -> bytes:
        return number + TRUE_UNSIGNED + long(TAG << 32) + LONG_OR

    @staticmethod
    def keep(slot: int, value: bytes) -> bytes:
        return const(0) + value + store("i64", slot)

    @staticmethod
    def is_int(local: int) -> bytes:
        return get(local) + long(32) + LONG_USHR + WRAP + const(TAG) + EQ

    def into(self, node: ast.expr) -> tuple[bytes, int]:
        """The code that works the value out, and the register that has it then."""
        number = fixed(node)
        if number is None and isinstance(node, ast.Name):
            return b"", self.slot(node.id)
        before = self.depth
        slot = self.between()
        code = self.to(slot, node)
        self.depth = before + 1
        return code, slot

    def read(self, slot: int, local: int) -> bytes:
        return const(0) + load("i64", slot) + put(local)

    def both(self, left: ast.expr, right: ast.expr) -> tuple[bytes, bytes]:
        """The code that has both operands in `x` and `y`, and the test that they are whole numbers."""
        first, a = self.into(left)
        number = fixed(right)
        if number is not None:
            return first + self.read(a, self.x) + long(TAG << 32 | number) + put(self.y), self.is_int(self.x)
        # A name on the left that the right side writes is not in our source.
        second, b = self.into(right)
        return first + second + self.read(a, self.x) + self.read(b, self.y), self.is_int(self.x) + self.is_int(self.y) + AND

    def index(self, node: ast.Subscript) -> tuple[bytes, int, int]:
        name = node.value.id
        boxed = {"H": H_BOXED, "S": S_BOXED}
        base = {"Q": Q, "K": K_DOUBLES, "C": C, "T": TEXT, **boxed}[name]
        index = fixed(node.slice)
        size = 3 if name in "HSK" else 1 if name == "T" else 2
        if index is not None:
            return const(0), base + (index << size), size
        code, slot = self.into(node.slice)
        limit = {"Q": 64, "K": 64, "C": 4, "T": 1 << 24}[name]
        # Not a whole number or outside of the array: the function is left.
        leave = self.is_int(self.x) + b"\x45" + get(self.x) + WRAP + const(limit) + b"\x4f" + OR
        return code + self.read(slot, self.x) + either(leave, b"\x00", b"") + get(self.x) + WRAP + const(size) + SHL, base, size

    def to(self, slot: int, node: ast.expr) -> bytes:
        number = fixed(node)
        if number is not None:
            return self.keep(slot, long(TAG << 32 | number))
        x, y = get(self.x), get(self.y)
        match node:
            case ast.Name():
                return self.keep(slot, const(0) + load("i64", self.slot(node.id)))
            case ast.NamedExpr():
                name = self.slot(node.target.id)
                return self.to(name, node.value) + self.keep(slot, const(0) + load("i64", name))
            case ast.UnaryOp(op=ast.Invert()):
                code, at = self.into(node.operand)
                return code + self.read(at, self.x) + self.keep(slot, self.box(self.to_int(self.x) + const(-1) + XOR))
            case ast.Subscript(value=ast.Name(id="T")) if self.text_by_call:
                code, at = self.into(node.slice)
                return code + self.read(at, self.x) + self.keep(slot, self.box(x + WRAP + CALL + unsigned(CHAR)))
            case ast.Subscript():
                address, base, _ = self.index(node)
                name = node.value.id
                if name in "HS":
                    return self.keep(slot, address + load("i64", base))
                if name == "K":
                    return address + load("i64", base) + put(self.sum) + self.keep(slot, get(self.sum))
                return address + load("u16" if name == "T" else "i32", base) + put(self.at) + self.keep(slot, self.box(get(self.at)))
            case ast.BinOp(op=ast.Add() | ast.Sub()):
                code, ints = self.both(node.left, node.right)
                add = isinstance(node.op, ast.Add)
                fast = x + WRAP + TRUE_SIGNED + y + WRAP + TRUE_SIGNED + (LONG_ADD if add else LONG_SUB) + tee(self.sum)
                fits = fast + get(self.sum) + WRAP + TRUE_SIGNED + LONG_EQ
                number = either(fits, self.box(get(self.sum) + WRAP), get(self.sum) + DOUBLE_OF_LONG + REINTERPRET, I64)
                slow = x + y + CALL + unsigned(SLOW_ADD if add else SLOW_SUB)
                return code + either(ints, number, slow, I64) + put(self.sum) + self.keep(slot, get(self.sum))
            case ast.BinOp():
                code, _ = self.both(node.left, node.right)
                right = y + WRAP if fixed(node.right) is not None else self.to_int(self.y)
                result = self.to_int(self.x) + right + OPERATORS[type(node.op)] + put(self.at)
                value = self.box(get(self.at))
                if isinstance(node.op, ast.RShift):
                    # From 2^31 on it is a double.
                    large = get(self.at) + TRUE_UNSIGNED + DOUBLE_OF_LONG + REINTERPRET
                    value = either(get(self.at) + const(0) + LESS, large, value, I64)
                return code + result + value + put(self.sum) + self.keep(slot, get(self.sum))
        raise NotImplementedError(ast.dump(node))

    def to_int(self, local: int) -> bytes:
        return either(self.is_int(local), get(local) + WRAP, get(local) + CALL + unsigned(TO_INT), I32)

    def test(self, node: ast.expr) -> bytes:
        match node:
            case ast.Compare():
                code, ints = self.both(node.left, node.comparators[0])
                less = isinstance(node.ops[0], ast.Lt)
                fast = get(self.x) + WRAP + get(self.y) + WRAP + (LESS if less else MORE_EQUAL)
                slow = get(self.x) + get(self.y) + CALL + unsigned(SLOW_LESS) + (b"" if less else b"\x45")
                self.depth = 0
                return code + either(ints, fast, slow, I32)
            case ast.BoolOp():
                return super().test(node)
        code, slot = self.into(node)
        self.depth = 0
        return code + self.read(slot, self.x) + self.to_int(self.x)

    def assign(self, target: ast.expr, value: ast.expr) -> bytes:
        if isinstance(target, ast.Name):
            code = self.to(self.slot(target.id), value)
            self.depth = 0
            return code
        code, slot = self.into(value)
        address, base, _ = self.index(target)
        self.depth = 0
        if target.value.id in "HS":
            return code + address + const(0) + load("i64", slot) + store("i64", base)
        # The array holds whole numbers only; anything else leaves the function.
        check = self.read(slot, self.y) + either(self.is_int(self.y) + b"\x45", b"\x00", b"")
        return code + address + check + get(self.y) + WRAP + store("i32", base)

    def merge(self, target: ast.Subscript, operator: ast.operator, value: ast.expr) -> bytes:
        return self.assign(target, ast.BinOp(target, operator, value))


def helpers() -> list[bytes]:
    """What the checked form calls for operands that are no whole numbers."""
    a_int = Checked.is_int(0)
    # Anything that is no number leaves the function.
    other = get(0) + long(48) + LONG_USHR + WRAP + const(0x7FFA) + SUB + const(6) + b"\x49"
    to_int = either(other, b"\x00", b"") + either(a_int, get(0) + WRAP, get(0) + LONG_OF_DOUBLE + b"\xfc\x06" + WRAP, I32)
    to_double = either(other, b"\x00", b"") + either(a_int, get(0) + WRAP + DOUBLE_OF_INT, get(0) + LONG_OF_DOUBLE, F64)
    pair = get(0) + CALL + unsigned(TO_DOUBLE) + get(1) + CALL + unsigned(TO_DOUBLE)
    bodies = [to_int, to_double, pair + b"\xa0" + REINTERPRET, pair + b"\xa1" + REINTERPRET, pair + b"\x63"]
    return [b"\x00" + body + b"\x0b" for body in bodies]


def section(number: int, items: list[bytes]) -> bytes:
    body = unsigned(len(items)) + b"".join(items)
    return bytes([number]) + unsigned(len(body)) + body


def text(word: str) -> bytes:
    return unsigned(len(word)) + word.encode()


def module(checked: bool) -> bytes:
    def make(parameters: list[str], source: str, by_call: bool = False, slots: int = SLOTS) -> bytes:
        return (Checked(parameters, by_call, slots) if checked else Typed(parameters, by_call)).function(source)

    bodies = [
        *helpers(),
        make([], BLOCK),
        make(["length"], UPDATE, slots=SLOTS + 1024),
        make(["length"], UPDATE, by_call=True, slots=SLOTS + 2048),
        b"\x00\x0b",
        make(["length"], OUT, by_call=True, slots=SLOTS + 3072),
    ]
    types = [
        bytes([0x60, 1, I32, 1, I32]), bytes([0x60, 1, I64, 1, I32]), bytes([0x60, 1, I64, 1, F64]),
        bytes([0x60, 2, I64, I64, 1, I64]), bytes([0x60, 2, I64, I64, 1, I32]), bytes([0x60, 0, 0]), bytes([0x60, 1, I32, 0]),
    ]
    kinds = [1, 2, 3, 3, 4, 5, 6, 6, 5, 6]
    names = {"block": BLOCK_AT, "update": UPDATE_AT, "update_out": UPDATE_OUT_AT, "nothing": NOTHING_AT, "out": OUT_AT}
    return b"\0asm\x01\0\0\0" + b"".join([
        section(1, types),
        section(2, [text("e") + text("char") + b"\x00\x00", text("e") + text("one") + b"\x00\x00"]),
        section(3, [unsigned(kind) for kind in kinds]),
        section(5, [b"\x01\x04" + unsigned(1024)]),
        section(7, [text("memory") + b"\x02\x00", *(text(name) + b"\x00" + unsigned(at) for name, at in names.items())]),
        section(10, [unsigned(len(body)) + body for body in bodies]),
    ])


if __name__ == "__main__":
    for name, checked in (("typed", False), ("checked", True)):
        (Path(sys.argv[1]) / f"{name}.wasm").write_bytes(module(checked))
