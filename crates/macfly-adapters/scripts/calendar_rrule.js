// Vorkommen einer Serie zwischen fromMs und toMs (Beginn-Zeitpunkte in ms), ohne App-Zugriff.
// `excludedMs`: ausgefallene oder einzeln geänderte Vorkommen (Vergleich pro Kalendertag).
// Ergebnis null: Die Regel nutzt Teile, die hier nicht ausgewertet werden.
function expandSeries(startMs, rrule, excludedMs, fromMs, toMs) {
  const DAY_NAMES = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"];
  const rule = {};
  for (const part of String(rrule).replace(/^RRULE:/, "").split(";")) {
    if (!part) continue;
    const [key, value] = part.split("=");
    rule[key] = value;
  }
  const known = ["FREQ", "INTERVAL", "COUNT", "UNTIL", "BYDAY", "BYMONTHDAY", "BYMONTH", "BYSETPOS", "WKST"];
  if (Object.keys(rule).some((k) => !known.includes(k))) return null;
  if (!["DAILY", "WEEKLY", "MONTHLY", "YEARLY"].includes(rule.FREQ)) return null;

  const s = new Date(startMs);
  const at = (y, m, d) => new Date(y, m, d, s.getHours(), s.getMinutes(), s.getSeconds());
  const dayKey = (d) => d.getFullYear() * 10000 + d.getMonth() * 100 + d.getDate();
  const nums = (v) => (v ? v.split(",").map(Number) : null);

  let untilMs = Infinity;
  if (rule.UNTIL) {
    const u = rule.UNTIL.match(/^(\d{4})(\d{2})(\d{2})(?:T(\d{2})(\d{2})(\d{2})(Z)?)?$/);
    if (!u) return null;
    if (!u[4]) untilMs = new Date(+u[1], +u[2] - 1, +u[3], 23, 59, 59).getTime();
    else if (u[7]) untilMs = Date.UTC(+u[1], +u[2] - 1, +u[3], +u[4], +u[5], +u[6]);
    else untilMs = new Date(+u[1], +u[2] - 1, +u[3], +u[4], +u[5], +u[6]).getTime();
  }
  const lastMs = Math.min(toMs, untilMs);
  const interval = Number(rule.INTERVAL || 1);
  const count = rule.COUNT ? Number(rule.COUNT) : Infinity;
  const byMonth = nums(rule.BYMONTH);
  const byMonthDay = nums(rule.BYMONTHDAY);
  const bySetPos = nums(rule.BYSETPOS);
  const byDay = rule.BYDAY
    ? rule.BYDAY.split(",").map((x) => ({ n: Number(x.slice(0, -2) || 0), day: DAY_NAMES.indexOf(x.slice(-2)) }))
    : null;

  const inMonth = (d) => !byMonth || byMonth.includes(d.getMonth() + 1);
  const onMonthDay = (d) => {
    if (!byMonthDay) return true;
    const len = new Date(d.getFullYear(), d.getMonth() + 1, 0).getDate();
    return byMonthDay.includes(d.getDate()) || byMonthDay.includes(d.getDate() - len - 1);
  };
  // Tage eines Monats oder Jahres, die zu BYDAY passen, auch nummeriert („2. Sonntag“).
  const onDays = (days) =>
    !byDay
      ? days
      : days.filter((d) =>
          byDay.some(({ n, day }) => {
            if (d.getDay() !== day) return false;
            if (n === 0) return true;
            const same = days.filter((x) => x.getDay() === day);
            return dayKey(same[n > 0 ? n - 1 : same.length + n] || new Date(0)) === dayKey(d);
          })
        );
  const monthDays = (y, m) => {
    const len = new Date(y, m + 1, 0).getDate();
    return Array.from({ length: len }, (_, i) => at(y, m, i + 1));
  };
  const pickInMonth = (y, m) => {
    const first = new Date(y, m, 1);
    const days = monthDays(first.getFullYear(), first.getMonth());
    if (!byDay && !byMonthDay) return days.filter((d) => d.getDate() === s.getDate());
    return onDays(days).filter(onMonthDay);
  };

  function period(p) {
    const step = p * interval;
    if (rule.FREQ === "DAILY") {
      return [at(s.getFullYear(), s.getMonth(), s.getDate() + step)].filter(
        (d) => (!byDay || byDay.some((b) => b.day === d.getDay())) && onMonthDay(d)
      );
    }
    if (rule.FREQ === "WEEKLY") {
      const back = (s.getDay() - DAY_NAMES.indexOf(rule.WKST || "MO") + 7) % 7;
      const days = byDay ? byDay.map((b) => b.day) : [s.getDay()];
      return Array.from({ length: 7 }, (_, i) =>
        at(s.getFullYear(), s.getMonth(), s.getDate() - back + step * 7 + i)
      ).filter((d) => days.includes(d.getDay()) && onMonthDay(d));
    }
    if (rule.FREQ === "MONTHLY") return pickInMonth(s.getFullYear(), s.getMonth() + step);
    const y = s.getFullYear() + step;
    const months = Array.from({ length: 12 }, (_, m) => m);
    if (byMonth) return months.flatMap((m) => pickInMonth(y, m));
    if (byDay) return onDays(months.flatMap((m) => monthDays(y, m))).filter(onMonthDay);
    if (byMonthDay) return months.flatMap((m) => pickInMonth(y, m));
    return pickInMonth(y, s.getMonth());
  }

  const excluded = new Set((excludedMs || []).map((ms) => dayKey(new Date(ms))));
  const out = [];
  let seen = 0;
  const take = (d) => {
    seen++;
    if (d.getTime() >= fromMs && !excluded.has(dayKey(d))) out.push(d.getTime());
  };
  if (startMs > toMs) return out;
  take(s);
  // Obergrenze nur gegen Regeln, die nie zutreffen (z. B. 30. Februar).
  for (let p = 0; p < 40000 && seen < count; p++) {
    let hits = period(p).filter(inMonth);
    hits.sort((a, b) => a - b);
    if (bySetPos) {
      hits = hits.filter((_, i) => bySetPos.includes(i + 1) || bySetPos.includes(i - hits.length));
    }
    for (const d of hits) {
      if (d.getTime() <= startMs) continue;
      if (d.getTime() > lastMs || seen >= count) return out;
      take(d);
    }
    const step = (p + 1) * interval;
    const next =
      rule.FREQ === "DAILY" ? new Date(s.getFullYear(), s.getMonth(), s.getDate() + step)
      : rule.FREQ === "WEEKLY" ? new Date(s.getFullYear(), s.getMonth(), s.getDate() - 6 + step * 7)
      : rule.FREQ === "MONTHLY" ? new Date(s.getFullYear(), s.getMonth() + step, 1)
      : new Date(s.getFullYear() + step, 0, 1);
    if (next.getTime() > lastMs) return out;
  }
  return out;
}
