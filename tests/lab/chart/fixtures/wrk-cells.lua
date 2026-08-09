-- Randomized cell addressing for the fleet capacity sweep: every request
-- targets one of `cells` named cells, so the measurement exercises the
-- ownership routing the fault chart depends on, not one hot cell.
local cells = 5000

init = function(args)
  if args[1] then cells = tonumber(args[1]) end
  math.randomseed(wrk.thread and wrk.thread.id or 0)
end

request = function()
  return wrk.format("GET", "/w/fault-" .. math.random(0, cells - 1))
end
