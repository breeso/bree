--!strict
local shipment_eligibility = require("./shipment_eligibility")

type Input = shipment_eligibility.Input

local LIMITS: { shipment_eligibility.ServiceLimit } = {
	{ service = "standard", max_weight_grams = 30000, origin_prefixes = { "M", "K" }, destination_prefixes = { "H", "M", "K" } },
	{ service = "express", max_weight_grams = 30000, origin_prefixes = { "M" }, destination_prefixes = { "H", "M" } },
}

-- A 1.2 kg standard parcel from Toronto to Montreal. Each test changes one thing.
local function parcel(): Input
	return {
		origin_postal_prefix = "M5V",
		destination_postal_prefix = "H2X",
		weight_grams = 1200,
		service = "standard",
		service_limits = LIMITS,
	}
end

test("a standard parcel on a served lane ships", function()
	expect(shipment_eligibility(parcel())).toEqual({ eligible = true, reason = "eligible" })
end)

test("a parcel exactly at the weight limit ships", function()
	local input = parcel()
	input.weight_grams = 30000
	expect(shipment_eligibility(input)).toEqual({ eligible = true, reason = "eligible" })
end)

test("one gram over the limit is overweight", function()
	local input = parcel()
	input.weight_grams = 30001
	expect(shipment_eligibility(input)).toEqual({ eligible = false, reason = "overweight" })
end)

test("express is capped at 20 kg, below the carrier's 30 kg", function()
	local input = parcel()
	input.service = "express"
	input.weight_grams = 22000
	expect(shipment_eligibility(input)).toEqual({ eligible = false, reason = "overweight" })
end)

test("a service the carrier does not list is unavailable", function()
	local input = parcel()
	input.service = "overnight"
	expect(shipment_eligibility(input).reason).toBe("service_unavailable")
end)

test("a destination the service does not reach is an unsupported lane", function()
	local input = parcel()
	input.destination_postal_prefix = "V6B"
	expect(shipment_eligibility(input).reason).toBe("unsupported_lane")
end)

test("a weight under one gram is rejected", function()
	local input = parcel()
	input.weight_grams = 0
	expect(function()
		shipment_eligibility(input)
	end).toBeInvalid("weight_grams")
end)

test("postal prefixes must be upper case", function()
	local input = parcel()
	input.origin_postal_prefix = "m5v"
	expect(function()
		shipment_eligibility(input)
	end).toBeInvalid("origin_postal_prefix")
end)
