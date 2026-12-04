module Aa
  owns Aa
    id    Id
    size  Int
  port Store
    query find id
      returns Aa or none
    command save aa

query grow aa
  returns Int
  writes Store
  does
    aa.size
