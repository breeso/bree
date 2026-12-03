--!strict
-- Whether an order ships free.

export type Input = {
	-- The order total before tax, in cents.
	order_total_cents: integer,
	country: "CA" | "US",
	coupon: string?,
}

export type Output = { free: boolean }

local THRESHOLD_CENTS = { CA = 7500, US = 5000 }

return function(input: Input): Output
	if input.coupon == "FREESHIP" then
		return { free = true }
	end
	return { free = input.order_total_cents >= THRESHOLD_CENTS[input.country] }
end
