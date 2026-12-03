--!strict
local free_shipping = require("./free_shipping")

test("US orders ship free from $50", function()
	expect(free_shipping({ order_total_cents = 5000, country = "US" })).toEqual({ free = true })
end)

test("a coupon ships anything free", function()
	expect(free_shipping({ order_total_cents = 100, country = "CA", coupon = "FREESHIP" }).free).toBe(true)
end)
