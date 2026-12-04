module Aa
  owns Aa
    id    Id
    size  Int
  port Store
    query find id
      returns Aa or none
    command save aa

query size_of aa
  returns Int
  does
    aa.size

query twice n is Int
  returns Int
  does
    n * 2
