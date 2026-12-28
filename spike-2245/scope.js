(function () { 'use strict'; function c(a) { return (function () { return a; }) && a + 1; }
function run(n) { let s = 1; for (let i = 0; i < n; i++) s = (s + c(i)) & 65535; return s; }
console.log(run(1000000)); })();
