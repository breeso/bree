--!strict
-- Decides whether a parcel can ship with the service the customer picked.
-- The caller passes in the carrier's current limits, so the rule never
-- fetches data.

-- A delivery service level.
export type Service = "standard" | "express" | "overnight"

-- The lanes and maximum weight of one service.
export type ServiceLimit = {
	service: Service,
	-- The heaviest parcel this service accepts, in grams.
	max_weight_grams: integer,
	-- Postal prefixes this service picks up from.
	origin_prefixes: { string },
	-- Postal prefixes this service delivers to.
	destination_prefixes: { string },
}

export type Input = {
	-- The first characters of the origin postal code, upper case, such as M5V.
	origin_postal_prefix: string,
	-- The first characters of the destination postal code, upper case, such as H2X.
	destination_postal_prefix: string,
	-- Parcel weight in grams.
	weight_grams: integer,
	service: Service,
	-- What the carrier offers right now, one entry per service.
	service_limits: { ServiceLimit },
}

-- Why the parcel can or cannot ship. Applications branch on this.
export type Reason = "eligible" | "overweight" | "unsupported_lane" | "service_unavailable"

export type Output = {
	eligible: boolean,
	reason: Reason,
}

-- Express is capped below some carriers' limits: heavy express parcels
-- were missing their delivery window.
local EXPRESS_MAX_GRAMS = 20000

local function is_postal_prefix(value: string): boolean
	return #value <= 5 and string.match(value, "^[A-Z0-9]+$") ~= nil
end

local function starts_with_any(value: string, prefixes: { string }): boolean
	for _, prefix in prefixes do
		if string.sub(value, 1, #prefix) == prefix then
			return true
		end
	end
	return false
end

return function(input: Input): Output
	if not is_postal_prefix(input.origin_postal_prefix) then
		invalid("origin_postal_prefix", "must be 1 to 5 upper-case letters or digits, such as M5V")
	end
	if not is_postal_prefix(input.destination_postal_prefix) then
		invalid("destination_postal_prefix", "must be 1 to 5 upper-case letters or digits, such as H2X")
	end
	if input.weight_grams < 1 then
		invalid("weight_grams", "must be at least 1 gram")
	end

	local limit: ServiceLimit? = nil
	for _, candidate in input.service_limits do
		if candidate.service == input.service then
			limit = candidate
			break
		end
	end

	if limit == nil then
		return { eligible = false, reason = "service_unavailable" }
	end

	local serves_origin = starts_with_any(input.origin_postal_prefix, limit.origin_prefixes)
	local serves_destination = starts_with_any(input.destination_postal_prefix, limit.destination_prefixes)
	if not serves_origin or not serves_destination then
		return { eligible = false, reason = "unsupported_lane" }
	end

	if input.service == "express" and input.weight_grams > EXPRESS_MAX_GRAMS then
		return { eligible = false, reason = "overweight" }
	end

	if input.weight_grams >= limit.max_weight_grams then
		return { eligible = false, reason = "overweight" }
	end

	return { eligible = true, reason = "eligible" }
end
