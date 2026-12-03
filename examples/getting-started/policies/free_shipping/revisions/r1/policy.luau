--!strict
local Contract = require("../../contracts/v1/types")

local THRESHOLD_CENTS = { CA = 7500, US = 5000 }

return function(input: Contract.Input): Contract.Output
	return { free = input.order_total_cents >= THRESHOLD_CENTS[input.country] }
end
