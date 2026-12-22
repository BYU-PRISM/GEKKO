param p1 >= 1 <= 5 := 3.3;
param p2 := 4.4;
param p3 := 5.0;
var v1 >= -3 <= 7.5 := 1.0;
var v2 := 2;
var v3 := 7;
subject to constraint1: ((v1+v2)+v3)=(((p1)*(p2))+p3);
minimize objective2:(((v2-1))^(2));
