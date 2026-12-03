-- Installed in test VMs before the sandbox is sealed.

local tests = {}

local function render(value, depth)
	depth = depth or 0
	local kind = type(value)
	if kind == "string" then
		return string.format("%q", value)
	elseif kind ~= "table" then
		return tostring(value)
	elseif depth > 4 then
		return "{...}"
	end
	local count = 0
	for _ in value do
		count += 1
	end
	if count == 0 then
		return "{}"
	end
	if count == #value then
		local items = {}
		for _, item in ipairs(value) do
			table.insert(items, render(item, depth + 1))
		end
		return "{ " .. table.concat(items, ", ") .. " }"
	end
	local keys = {}
	for key in value do
		table.insert(keys, key)
	end
	table.sort(keys, function(a, b)
		return tostring(a) < tostring(b)
	end)
	local items = {}
	for _, key in keys do
		local name = if type(key) == "string" and string.match(key, "^[%a_][%w_]*$") then key else "[" .. render(key) .. "]"
		table.insert(items, name .. " = " .. render(value[key], depth + 1))
	end
	return "{ " .. table.concat(items, ", ") .. " }"
end

local function equal(a, b)
	if type(a) ~= "table" or type(b) ~= "table" then
		return a == b
	end
	for key, value in a do
		if not equal(value, b[key]) then
			return false
		end
	end
	for key in b do
		if a[key] == nil then
			return false
		end
	end
	return true
end

-- Split a Bree error ("...\31bree\31<code>\31<field>\31<message>").
local function decode(err)
	local text = tostring(err)
	local code, field, message = string.match(text, "\31bree\31([^\31]*)\31([^\31]*)\31(.*)$")
	if code then
		return code, field, message
	end
	return nil, nil, text
end

local function describe(err)
	local code, field, message = decode(err)
	if code == "invalid_input" then
		return "invalid input at " .. field .. ": " .. message
	elseif code then
		return code .. ": " .. message
	end
	return message
end

function test(name, body)
	if type(name) ~= "string" or type(body) ~= "function" then
		error('use test("name", function() ... end)', 2)
	end
	table.insert(tests, { name = name, body = body })
end

function expect(actual)
	return {
		toBe = function(expected)
			if actual ~= expected then
				error("expected " .. render(expected) .. ", got " .. render(actual), 2)
			end
		end,
		toEqual = function(expected)
			if not equal(actual, expected) then
				error("expected " .. render(expected) .. "\n     got " .. render(actual), 2)
			end
		end,
		toBeInvalid = function(field)
			if type(actual) ~= "function" then
				error('toBeInvalid needs a function: expect(function() ... end).toBeInvalid("' .. tostring(field) .. '")', 2)
			end
			local ok, err = pcall(actual)
			if ok then
				error("expected invalid input at " .. field .. ", but the rule made a decision", 2)
			end
			local code, got = decode(err)
			if code ~= "invalid_input" or got ~= field then
				error("expected invalid input at " .. field .. ", got " .. describe(err), 2)
			end
		end,
	}
end

function __bree_tests()
	return tests
end

function __bree_describe(err)
	return describe(err)
end

-- What `require` returns in a test for a rule: the rule, called the way the
-- engine calls it, with the input and output checked against its types.
function __bree_wrap(path)
	return function(input)
		local ok, result = __bree_call(path, input)
		if ok then
			return result
		end
		error(result, 2)
	end
end
