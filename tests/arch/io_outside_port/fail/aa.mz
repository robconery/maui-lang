module Aa
  owns Aa
    id    Id
    size  Int
  port Store
    query find id
      returns Aa or none
    command save aa

query lookup id
  returns Aa or none
  reads Store
  does
    Mailer.find id
