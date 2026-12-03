--!strict
local Contract = require("../../contracts/v1/types")

type Input = Contract.Input
type Output = Contract.Output

-- Express is capped below some carriers' limits: heavy express parcels
-- were missing their delivery window.
local EXPRESS_MAX_GRAMS = 20000

local function startsWithAny(value: string, prefixes: { string }): boolean
	for _, prefix in prefixes do
		if string.sub(value, 1, #prefix) == prefix then
			return true
		end
	end
	return false
end

return function(input: Input): Output
	local limit: Contract.ServiceLimit? = nil
	for _, candidate in input.service_limits do
		if candidate.service == input.service then
			limit = candidate
			break
		end
	end

	if limit == nil then
		return { eligible = false, reason = "service_unavailable" }
	end

	local servesOrigin = startsWithAny(input.origin_postal_prefix, limit.origin_prefixes)
	local servesDestination = startsWithAny(input.destination_postal_prefix, limit.destination_prefixes)
	if not servesOrigin or not servesDestination then
		return { eligible = false, reason = "unsupported_lane" }
	end

	if input.service == "express" and input.weight_grams > EXPRESS_MAX_GRAMS then
		return { eligible = false, reason = "overweight" }
	end

	if input.weight_grams > limit.max_weight_grams then
		return { eligible = false, reason = "overweight" }
	end

	return { eligible = true, reason = "eligible" }
end
