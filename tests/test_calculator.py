import pytest

from tools.calculator import Calculator


@pytest.fixture
def calc():
    return Calculator()


class TestCalculator:
    def test_basic_addition(self, calc):
        assert calc.run(expression="2 + 3") == "5"

    def test_multiplication(self, calc):
        assert calc.run(expression="4 * 5") == "20"

    def test_complex_expression(self, calc):
        assert calc.run(expression="(3 + 4) * 2") == "14"

    def test_power(self, calc):
        assert calc.run(expression="2 ** 10") == "1024"

    def test_float_division(self, calc):
        result = calc.run(expression="10 / 3")
        assert "3.33" in result

    def test_integer_division(self, calc):
        assert calc.run(expression="10 // 3") == "3"

    def test_modulo(self, calc):
        assert calc.run(expression="10 % 3") == "1"

    def test_negative(self, calc):
        assert calc.run(expression="-5 + 3") == "-2"

    def test_float_result_integer(self, calc):
        assert calc.run(expression="6 / 2") == "3"

    def test_unary_plus(self, calc):
        assert calc.run(expression="+5") == "5"

    def test_nested_parens(self, calc):
        assert calc.run(expression="((2 + 3) * (4 - 1))") == "15"

    def test_invalid_expression(self, calc):
        result = calc.run(expression="abc")
        assert "计算失败" in result

    def test_division_by_zero(self, calc):
        result = calc.run(expression="1 / 0")
        assert "计算失败" in result

    def test_tool_interface(self, calc):
        assert calc.name == "calculator"
        assert calc.description
        assert "expression" in calc.parameters["properties"]
        assert "expression" in calc.parameters["required"]

    def test_validate_args_ok(self, calc):
        assert calc.validate_args({"expression": "1+1"}) == []

    def test_validate_args_missing(self, calc):
        errors = calc.validate_args({})
        assert len(errors) == 1
        assert "expression" in errors[0]
