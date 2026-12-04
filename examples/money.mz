module Money
  owns Money as Int
  note Money is whole cents.

query share of: money, among: count is Int
  returns Money
  requires count > 0
  requires money >= 0
  ensures  result * count <= money
  ensures  money - result * count < count
  example
    given money == 100
    given count == 3
    share of: money, among: count
    then result == 33
  example nobody to share with
    given count == 0
    share of: money, among: count
    then rejected
  does
    money / count
