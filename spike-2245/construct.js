(function () { 'use strict'; function P(a) { this.x = a; }
function run(n) { let s = 1; for (let i = 0; i < n; i++) s = (s + new P(i).x) & 65535; return s; }
console.log(run(1000000)); })();
