#!/bin/sh
# 直连线路统计，装在信令节点的 /usr/local/bin/meowo-stats。
# 用法：meowo-stats [天数，默认 7]        汇总
#       meowo-stats recent [条数，默认 20]  最近的失败和断线明细
db=/var/lib/meowo-signal/metrics.db

if [ "$1" = recent ]; then
  n=${2:-20}
  case $n in *[!0-9]*|'') echo "条数要是数字" >&2; exit 1;; esac
  sqlite3 -header -column "$db" <<SQL
select datetime(at/1000,'unixepoch','+8 hours') as 时间, coalesce(kind,'connect') as 类型,
  stage as 原因, via as 信令, route as 路线, client as 设备, device as 设备号,
  up_ms/1000 as 连了秒, away_ms/1000 as 后台秒, steps as 过程
from connects where not ok order by at desc limit $n;
SQL
  exit
fi

days=${1:-7}
case $days in *[!0-9]*|'') echo "天数要是数字" >&2; exit 1;; esac
sqlite3 -header -column "$db" <<SQL
with recent as (select * from connects where at > (strftime('%s','now') - $days*86400) * 1000),
conn as (select * from recent where coalesce(kind,'connect') = 'connect'),
drops as (select * from recent where kind = 'drop'),
ok as (select total_ms from conn where ok order by total_ms)
select '建连 总计' as 分组, count(*) as 次数, coalesce(sum(ok),0) as 成功,
  round(100.0*sum(ok)/count(*),1) as 成功率,
  (select total_ms from ok limit 1 offset (select count(*)/2 from ok)) as 中位ms,
  (select total_ms from ok limit 1 offset (select count(*)*9/10 from ok)) as P90ms
from conn
union all
select '信令 ' || coalesce(nullif(via,''),'未连上'), count(*), sum(ok), round(100.0*sum(ok)/count(*),1),
  cast(avg(case when ok then total_ms end) as int), max(case when ok then total_ms end)
from conn group by via
union all
select '路线 ' || route, count(*), count(*), null, cast(avg(total_ms) as int), max(total_ms)
from conn where ok group by route
union all
select '失败 ' || stage, count(*), 0, null, null, null from conn where not ok group by stage
union all
select '设备 ' || client, count(*), sum(ok), round(100.0*sum(ok)/count(*),1),
  cast(avg(case when ok then total_ms end) as int), null
from conn group by client;
SQL

echo
echo "连上后断开（连了多久、断前在后台待了多久，单位秒）"
sqlite3 -header -column "$db" <<SQL
with drops as (select * from connects
  where kind = 'drop' and at > (strftime('%s','now') - $days*86400) * 1000)
select '断开 总计' as 分组, count(*) as 次数, count(distinct device) as 手机数,
  cast(avg(up_ms)/1000 as int) as 平均连了秒,
  sum(case when away_ms > 30000 then 1 else 0 end) as 后台超30秒
from drops
union all
select '原因 ' || coalesce(stage,'?'), count(*), count(distinct device), cast(avg(up_ms)/1000 as int),
  sum(case when away_ms > 30000 then 1 else 0 end)
from drops group by stage
union all
select '路线 ' || coalesce(nullif(route,''),'?'), count(*), count(distinct device), cast(avg(up_ms)/1000 as int),
  sum(case when away_ms > 30000 then 1 else 0 end)
from drops group by route
union all
select '设备 ' || client, count(*), count(distinct device), cast(avg(up_ms)/1000 as int),
  sum(case when away_ms > 30000 then 1 else 0 end)
from drops group by client;
SQL
