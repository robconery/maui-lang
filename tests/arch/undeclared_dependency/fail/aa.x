module Aa
  owns Aa
    id    Id
    size  Int
  port Store
    query find id
      returns Aa or none
    command save aa

query bigger aa
  returns Int
  does
    let b = Bb.make aa.size
    aa.size
