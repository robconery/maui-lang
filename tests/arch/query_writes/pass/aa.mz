module Aa
  owns Aa
    id    Id
    size  Int
  port Store
    query find id
      returns Aa or none
    command save aa

command grow aa
  writes Store
  does
    Store.save aa with size: aa.size + 1
