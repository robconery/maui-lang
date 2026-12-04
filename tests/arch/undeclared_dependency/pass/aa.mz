module Aa
  owns Aa
    id    Id
    size  Int
  uses Bb
  port Store
    query find id
      returns Aa or none
    command save aa

query bigger aa
  returns Bb
  does
    Bb.make aa.size
