// SPIKE (#2245): calls of every kind, while the collector runs at every allocation.
var out = [];
function log(x) { out.push(String(x)); }

// Plain and method calls, recursion.
function add(a, b) { var t = a + b; return t; }
var o = { k: 3, m(a) { return a + this.k; } };
function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
var s = 0;
for (var i = 0; i < 200; i++) s = (s + add(i, 1) + o.m(i)) | 0;
log("plain " + s + " " + fib(15));

// Closures made inside a borrowed frame: its environments are closed and must become its own.
function counter(start) {
  var n = start;
  return function () { n++; return n; };
}
var cs = [];
for (var i = 0; i < 50; i++) cs.push(counter(i));
var t = 0;
for (var j = 0; j < 3; j++) for (var c of cs) t += c();
log("closures " + t);
function outer(x) {
  function inner(y) { return x + y; }
  let z = 0;
  for (let q = 0; q < 5; q++) { z += inner(q); (() => q)(); }
  return z;
}
log("inner " + outer(10));

// Exceptions through frames that borrow.
function thrower(n) { if (n === 0) throw new Error("bottom"); return thrower(n - 1) + 1; }
var caught = 0;
for (var i = 0; i < 30; i++) { try { thrower(i % 7); } catch (e) { caught++; } }
log("caught " + caught);
function finallyCase() { try { return add(1, 2); } finally { add(3, 4); } }
log("finally " + finallyCase());

// Generators and async functions call plain functions; their own frames are not borrowed.
function* gen(n) { for (var i = 0; i < n; i++) yield add(i, i); }
var g = 0;
for (var v of gen(40)) g += v;
log("generator " + g);
async function af(x) { var a = await add(x, 1); return o.m(a); }
var asum = 0;
for (var i = 0; i < 20; i++) af(i).then(function (v) { asum += v; });
Promise.resolve().then(function () { return Promise.resolve(); }).then(function () { print("async " + asum); });

// A proxy without an `apply` trap: the slot holds the proxy, not the function. Revoked during the call.
var pr = Proxy.revocable(function (a) { pr.revoke(); var junk = []; for (var i = 0; i < 100; i++) junk.push({ i }); return a * 2; }, {});
log("proxy " + pr.proxy(21));

// The variable that held the function changes during its call.
var f = function (a) { f = null; var junk = []; for (var i = 0; i < 100; i++) junk.push([i]); return a + 1; };
log("replaced " + f(1));

// Bound functions, call and apply, callbacks from built-ins, getters.
var bound = add.bind(null, 100);
log("bound " + bound(5) + " " + add.call(null, 2, 3) + " " + add.apply(null, [4, 5]));
log("map " + [1, 2, 3].map(function (x) { return o.m(x); }).join());
var getter = { get v() { return add(this.w, 1); }, w: 41 };
log("getter " + getter.v);
log("sort " + [5, 3, 9, 1].sort(function (a, b) { return a - b; }).join());

// Classes with private names: their environments carry a private stack.
class P {
  #x;
  constructor(x) { this.#x = x; }
  get() { return this.#x + add(0, 0); }
  static make(x) { return new P(x); }
}
var ps = 0;
for (var i = 0; i < 30; i++) ps += P.make(i).get();
log("class " + ps);

// Sloppy `this`, `arguments`, direct `eval`, `with`.
function sloppyThis() { return typeof this; }
log("sloppy " + sloppyThis() + " " + sloppyThis.call(5));
function args() { return arguments.length + arguments[0]; }
log("arguments " + args(10, 20, 30));
function withEval(a) { return eval("a + 1"); }
log("eval " + withEval(41));
function withStatement(obj) { with (obj) { return p + add(p, 1); } }
log("with " + withStatement({ p: 2 }));
function deep(n) { return n === 0 ? 0 : 1 + deep(n - 1); }
log("deep " + deep(300));
try { (function r() { r(); })(); } catch (e) { log("overflow " + e.constructor.name); }

// Realms are not reachable from here; new Function is.
var nf = new Function("a", "b", "return a * b;");
log("function " + nf(6, 7));

out.join("|");
