module Signup
  owns Signup
    email   Text
    token   Text
    status  pending | confirmed
  port Signups
    query find email is Text
      returns Signup or none
    command save signup

query fresh email is Text, using: token is Text
  returns Signup
  ensures result.status == pending
  example
    given email == "rob@example.com"
    given token == "abc"
    fresh email, using: token
    then result.email == "rob@example.com" and result.status == pending
  does
    Signup with email: email, token: token, status: pending

command register signup
  reads Signups
  writes Signups
  requires signup.status == pending
  requires Signups.find signup.email == none
  ensures  Signups.find signup.email == signup
  example
    given Signups.find signup.email == none
    register signup
    then Signups.find signup.email == signup
  example same email twice
    given Signups.find signup.email == signup
    register signup
    then rejected
  does
    Signups.save signup

command confirm signup, using: token is Text
  writes Signups
  requires signup.status == pending
  requires token == signup.token
  ensures  signup.status == confirmed
  example
    given signup.token == "abc"
    confirm signup, using: "abc"
    then signup.status == confirmed
  example wrong token
    given signup.token == "abc"
    confirm signup, using: "nope"
    then rejected
  does
    Signups.save signup with status: confirmed
